use std::collections::HashMap;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, Global, Task};
use rustle_jobs::{Job, JobStore, JobStoreError, JobUid, RunSummary, RunUid, Skipped, list_order};
use rustle_macos::MacLocalTime;
use rustle_session::Library;
use rustle_store::SqliteStore;
use rustle_term::Block;

use super::live::{LogTexts, log_blocks};
use super::scheduler::{SEEN_KEY, closed_gap, skipped_entry};
use crate::recorder::{Recorder, now_ms, random_bytes};

const UNAVAILABLE: &str = "the job store is not available";

type RunMap = HashMap<JobUid, Arc<[RunSummary]>>;
type Stored = (Vec<Job>, RunMap);
type Reply<T> = oneshot::Receiver<Result<(Stored, T), JobStoreError>>;

#[derive(Debug, Clone)]
pub struct RunLog {
    pub summary: RunSummary,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Load {
    #[default]
    Pending,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct JobCenter {
    jobs: Arc<[Job]>,
    runs: Arc<RunMap>,
    load: Load,
}

impl Global for JobCenter {}

/// Describes a store failure for the banner.
///
/// # Arguments
/// * `error` - The failure.
///
/// # Returns
/// The detail line.
pub fn failure_text(error: &JobStoreError) -> String {
    match error {
        JobStoreError::Io(message)
        | JobStoreError::Database(message)
        | JobStoreError::Corrupt(message)
        | JobStoreError::Residue(message) => message.clone(),
        JobStoreError::UnknownJob => "the job no longer exists".to_string(),
        JobStoreError::UnknownRun => "the run no longer exists".to_string(),
    }
}

/// Sorts jobs as the list shows them.
///
/// # Arguments
/// * `jobs` - The jobs.
///
/// # Returns
/// The same jobs, by name and then creation time.
pub fn sorted(mut jobs: Vec<Job>) -> Vec<Job> {
    jobs.sort_by(list_order);
    jobs
}

/// Draws a new job id from the system random source.
///
/// # Returns
/// The id, or `None` when the random source cannot be read.
pub fn new_job_uid() -> Option<JobUid> {
    random_bytes().ok().map(JobUid::from_bytes)
}

impl JobCenter {
    /// Returns the saved jobs in list order.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The jobs, empty before the first load.
    pub fn jobs(cx: &App) -> Arc<[Job]> {
        cx.try_global::<Self>()
            .map(|center| Arc::clone(&center.jobs))
            .unwrap_or_default()
    }

    /// Finds a saved job.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uid` - The job.
    ///
    /// # Returns
    /// A copy of the job, or `None` when it is gone.
    pub fn job(cx: &App, uid: &JobUid) -> Option<Job> {
        Self::jobs(cx).iter().find(|job| job.uid == *uid).cloned()
    }

    /// Returns a job's newest stored run.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uid` - The job.
    ///
    /// # Returns
    /// The run, or `None` when the job never ran.
    pub fn latest(cx: &App, uid: &JobUid) -> Option<RunSummary> {
        Self::runs(cx, uid).first().cloned()
    }

    /// Returns a job's stored runs.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uid` - The job.
    ///
    /// # Returns
    /// Its runs and skipped entries, newest first; empty when it never ran.
    pub fn runs(cx: &App, uid: &JobUid) -> Arc<[RunSummary]> {
        cx.try_global::<Self>()
            .and_then(|center| center.runs.get(uid).cloned())
            .unwrap_or_else(|| Arc::from(Vec::new()))
    }

    /// Returns how the last load went.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// Pending before the first answer, then ready or the failure.
    pub fn load(cx: &App) -> Load {
        cx.try_global::<Self>()
            .map(|center| center.load.clone())
            .unwrap_or_default()
    }

    /// Replaces the jobs with what the store holds now.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `stored` - The stored jobs and each job's newest run.
    fn set(cx: &mut App, stored: Stored) {
        let (jobs, runs) = stored;
        cx.set_global(Self {
            jobs: sorted(jobs).into(),
            runs: Arc::new(runs),
            load: Load::Ready,
        });
    }

    /// Records that the jobs could not be read, keeping the last list.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `message` - The detail line.
    pub fn fail(cx: &mut App, message: String) {
        let jobs = Self::jobs(cx);
        let runs = cx
            .try_global::<Self>()
            .map(|center| Arc::clone(&center.runs))
            .unwrap_or_default();
        cx.set_global(Self {
            jobs,
            runs,
            load: Load::Failed(message),
        });
    }

    /// Queues work on the store thread and returns the jobs it leaves.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `work` - The change, run before the jobs are read back.
    ///
    /// # Returns
    /// The reply with the jobs and each job's newest run, or `None` without a store.
    fn query<T: Send + 'static>(
        cx: &App,
        work: impl FnOnce(&mut SqliteStore) -> Result<T, JobStoreError> + Send + 'static,
    ) -> Option<Reply<T>> {
        let recorder = cx.try_global::<Recorder>()?;
        Some(recorder.query(move |library: &mut Library<SqliteStore>| {
            let store = library.store_mut();
            let value = work(store)?;
            let jobs = store.jobs()?;
            let mut runs = RunMap::new();
            for job in &jobs {
                let stored = store.runs(&job.uid)?;
                if !stored.is_empty() {
                    runs.insert(job.uid, stored.into());
                }
            }
            Ok(((jobs, runs), value))
        }))
    }

    /// Runs a change on the store thread and publishes the jobs it leaves.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `work` - The change.
    ///
    /// # Returns
    /// A task that ends with the failure text, if any.
    fn change<T: Send + 'static>(
        cx: &mut App,
        work: impl FnOnce(&mut SqliteStore) -> Result<T, JobStoreError> + Send + 'static,
    ) -> Task<Result<T, String>> {
        let reply = Self::query(cx, work);
        cx.spawn(async move |cx| {
            let Some(reply) = reply else {
                return Err(UNAVAILABLE.to_string());
            };
            match reply.await {
                Ok(Ok((stored, value))) => {
                    cx.update(|cx| Self::set(cx, stored));
                    Ok(value)
                }
                Ok(Err(error)) => Err(failure_text(&error)),
                Err(_) => Err(UNAVAILABLE.to_string()),
            }
        })
    }

    /// Reads the jobs again; a failure keeps the last list and is shown as a banner.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    pub fn reload(cx: &mut App) {
        Self::apply(cx, |_| Ok(()));
    }

    /// Repairs run history after a crash, applies the history limits, then loads the jobs; call once at startup.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    pub fn start(cx: &mut App) {
        Self::apply(cx, |store| {
            store.reconcile_runs()?;
            store.trim_runs(now_ms()).map(|_| ())
        });
    }

    /// Logs scheduled fires that did not happen, applies the history limits, then loads the jobs again.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `skipped` - The entries.
    pub fn skip(cx: &mut App, skipped: Vec<Skipped>) {
        Self::apply(cx, move |store| {
            for entry in &skipped {
                match store.skip_run(entry) {
                    Ok(()) | Err(JobStoreError::UnknownJob) => {}
                    Err(error) => return Err(error),
                }
            }
            store.trim_runs(now_ms()).map(|_| ())
        });
    }

    /// Logs the fires that fell while Rustle was closed and notes the time; call once the jobs are loaded.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `now` - The current time in Unix milliseconds.
    pub fn log_closed(cx: &mut App, now: i64) {
        Self::apply(cx, move |store| {
            let jobs = store.jobs()?;
            if !jobs.iter().any(|job| job.schedule.is_on()) {
                return Ok(());
            }
            let seen = store
                .meta(SEEN_KEY)?
                .and_then(|text| text.parse::<i64>().ok());
            for fire in
                seen.map_or_else(Vec::new, |seen| closed_gap(&jobs, seen, now, &MacLocalTime))
            {
                let entry = random_bytes()
                    .ok()
                    .and_then(|bytes| skipped_entry(&fire, RunUid::from_bytes(bytes)));
                if let Some(entry) = entry {
                    store.skip_run(&entry)?;
                }
            }
            store.set_meta(SEEN_KEY, &now.to_string())?;
            store.trim_runs(now).map(|_| ())
        });
    }

    /// Notes the time the scheduler last looked, so a later start can tell what fell while Rustle was closed.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `now` - The current time in Unix milliseconds.
    pub fn note_seen(cx: &App, now: i64) {
        if let Some(recorder) = cx.try_global::<Recorder>() {
            recorder.write(move |library| {
                library
                    .store_mut()
                    .set_meta(SEEN_KEY, &now.to_string())
                    .ok();
                Ok(())
            });
        }
    }

    /// Notes the time at quit while any job is scheduled.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    pub fn note_quit(cx: &App) {
        if Self::jobs(cx).iter().any(|job| job.schedule.is_on()) {
            Self::note_seen(cx, now_ms());
        }
    }

    /// Applies the history limits, then loads the jobs again.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    pub fn trim(cx: &mut App) {
        Self::apply(cx, |store| store.trim_runs(now_ms()).map(|_| ()));
    }

    /// Runs a change whose failure is shown as the list's failure.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `work` - The change, run on the store thread before the jobs are read.
    fn apply(
        cx: &mut App,
        work: impl FnOnce(&mut SqliteStore) -> Result<(), JobStoreError> + Send + 'static,
    ) {
        let task = Self::change(cx, work);
        cx.spawn(async move |cx| {
            if let Err(message) = task.await {
                cx.update(|cx| Self::fail(cx, message));
            }
        })
        .detach();
    }

    /// Saves a new or edited job.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `job` - The job.
    ///
    /// # Returns
    /// A task that ends with the failure text, if any.
    pub fn save(cx: &mut App, job: Job) -> Task<Result<(), String>> {
        Self::change(cx, move |store| store.save(&job))
    }

    /// Remembers the values typed for a job's non-secret variables.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uid` - The job.
    /// * `values` - Name and value pairs of the non-secret variables.
    ///
    /// # Returns
    /// A task that ends with the failure text, if any.
    pub fn remember(
        cx: &mut App,
        uid: JobUid,
        values: Vec<(String, String)>,
    ) -> Task<Result<(), String>> {
        Self::change(cx, move |store| store.remember_values(&uid, &values))
    }

    /// Deletes a job and its runs.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uid` - The job.
    ///
    /// # Returns
    /// A task that ends with the failure text, if any.
    pub fn delete(cx: &mut App, uid: JobUid) -> Task<Result<(), String>> {
        Self::change(cx, move |store| match store.delete(&uid) {
            Ok(_) | Err(JobStoreError::UnknownJob) => Ok(()),
            Err(error) => Err(error),
        })
    }

    /// Deletes runs and their output.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uids` - The runs.
    ///
    /// # Returns
    /// A task with the bytes freed, or the failure text.
    pub fn delete_runs(cx: &mut App, uids: Vec<RunUid>) -> Task<Result<u64, String>> {
        Self::change(cx, move |store| store.delete_runs(&uids))
    }

    /// Deletes every finished run of a job.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `job` - The job.
    ///
    /// # Returns
    /// A task with the bytes freed, or the failure text.
    pub fn clear_runs(cx: &mut App, job: JobUid) -> Task<Result<u64, String>> {
        Self::change(cx, move |store| store.clear_runs(&job))
    }

    /// Reads a stored run with its output rebuilt as blocks.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `uid` - The run.
    /// * `texts` - The lines shown for a step that never ran and for output that was not kept.
    ///
    /// # Returns
    /// A task with the run, `None` when it no longer exists, or the failure text.
    pub fn run_log(cx: &App, uid: RunUid, texts: LogTexts) -> Task<Result<Option<RunLog>, String>> {
        let reply = cx.try_global::<Recorder>().map(|recorder| {
            recorder.query(move |library: &mut Library<SqliteStore>| {
                library.store_mut().run(&uid).map(|stored| {
                    stored.map(|stored| RunLog {
                        blocks: log_blocks(&stored.steps, &texts),
                        summary: stored.summary,
                    })
                })
            })
        });
        cx.background_executor().spawn(async move {
            let Some(reply) = reply else {
                return Err(UNAVAILABLE.to_string());
            };
            match reply.await {
                Ok(result) => result.map_err(|error| failure_text(&error)),
                Err(_) => Err(UNAVAILABLE.to_string()),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use rustle_jobs::Step;

    fn job(name: &str, created_ms: i64) -> Job {
        Job {
            uid: new_job_uid().unwrap(),
            name: name.to_string(),
            description: String::new(),
            steps: vec![Step::new("true")],
            variables: Vec::new(),
            env: Vec::new(),
            cwd: String::new(),
            mode: rustle_jobs::Mode::Visible,
            schedule: rustle_jobs::Schedule::Off,
            created_ms,
            updated_ms: created_ms,
        }
    }

    #[test]
    fn jobs_sort_by_name_ignoring_case_then_age() {
        let names: Vec<String> = sorted(vec![
            job("deploy", 3),
            job("Backup", 1),
            job("Deploy", 2),
            job("archive", 9),
        ])
        .into_iter()
        .map(|job| format!("{}:{}", job.name, job.created_ms))
        .collect();
        assert_eq!(names, vec!["archive:9", "Backup:1", "Deploy:2", "deploy:3"]);
    }

    #[test]
    fn new_ids_differ_and_failures_read_as_text() {
        assert_ne!(new_job_uid(), new_job_uid());
        assert_eq!(
            failure_text(&JobStoreError::Database("disk I/O error".to_string())),
            "disk I/O error"
        );
        assert_eq!(
            failure_text(&JobStoreError::UnknownJob),
            "the job no longer exists"
        );
    }
}
