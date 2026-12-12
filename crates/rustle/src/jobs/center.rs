use std::collections::HashMap;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, Global, Task};
use rustle_jobs::{Job, JobStore, JobStoreError, JobUid, RunSummary, list_order};
use rustle_session::Library;
use rustle_store::SqliteStore;

use crate::recorder::{Recorder, random_bytes};

const UNAVAILABLE: &str = "the job store is not available";

type Latest = HashMap<JobUid, RunSummary>;
type Stored = (Vec<Job>, Latest);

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
    latest: Arc<Latest>,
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
        cx.try_global::<Self>()
            .and_then(|center| center.latest.get(uid).cloned())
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
        let (jobs, latest) = stored;
        cx.set_global(Self {
            jobs: sorted(jobs).into(),
            latest: Arc::new(latest),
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
        let latest = cx
            .try_global::<Self>()
            .map(|center| Arc::clone(&center.latest))
            .unwrap_or_default();
        cx.set_global(Self {
            jobs,
            latest,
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
    fn query(
        cx: &App,
        work: impl FnOnce(&mut SqliteStore) -> Result<(), JobStoreError> + Send + 'static,
    ) -> Option<oneshot::Receiver<Result<Stored, JobStoreError>>> {
        let recorder = cx.try_global::<Recorder>()?;
        Some(recorder.query(move |library: &mut Library<SqliteStore>| {
            let store = library.store_mut();
            work(store)?;
            let jobs = store.jobs()?;
            let mut latest = Latest::new();
            for job in &jobs {
                if let Some(run) = store.runs(&job.uid)?.into_iter().next() {
                    latest.insert(job.uid, run);
                }
            }
            Ok((jobs, latest))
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
    fn change(
        cx: &mut App,
        work: impl FnOnce(&mut SqliteStore) -> Result<(), JobStoreError> + Send + 'static,
    ) -> Task<Result<(), String>> {
        let reply = Self::query(cx, work);
        cx.spawn(async move |cx| {
            let Some(reply) = reply else {
                return Err(UNAVAILABLE.to_string());
            };
            match reply.await {
                Ok(Ok(stored)) => {
                    cx.update(|cx| Self::set(cx, stored));
                    Ok(())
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
        let task = Self::change(cx, |_| Ok(()));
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
