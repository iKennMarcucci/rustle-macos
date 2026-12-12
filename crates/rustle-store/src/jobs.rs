use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;

use rustle_jobs::{
    EnvVar, Every, Job, JobStore, JobStoreError, JobUid, MAX_MISSED, Mode, NewRun, Outcome, Policy,
    RunStatus, RunSummary, RunUid, Schedule, SkipReason, Skipped, Step, StepRecord, StepResult,
    StepState, StoredRun, Trigger, Unit, Variable, expired,
};
use rustle_session::StoreError;

use crate::fsutil::{remove_path, tree_size};
use crate::segment::{
    ROTATE_AT, append_frame, encode_frame, read_frame, segment_name, segment_number,
};
use crate::sqlite::{Row, SqlError, Value};
use crate::store::{SqliteStore, TRASH_DIR, private_dir};

pub const RUNS_DIR: &str = "job-runs";
const JOB_COLUMNS: &str = "id, uid, name, description, cwd, mode, schedule_kind, schedule_value, schedule_anchor, created, updated";
const RUN_COLUMNS: &str = "r.uid, j.uid, r.trigger, r.state, r.outcome, r.step, r.reason, r.skipped, r.started, r.finished, r.bytes";
const STEP_COLUMNS: &str =
    "step, attempt, command, exit, state, started, duration, segment, offset, length";

impl From<SqlError> for JobStoreError {
    fn from(error: SqlError) -> Self {
        JobStoreError::Database(error.0)
    }
}

/// Converts a session store failure.
///
/// # Arguments
/// * `error` - The failure.
///
/// # Returns
/// The same failure for the job store.
fn from_store(error: StoreError) -> JobStoreError {
    match error {
        StoreError::Io(message) => JobStoreError::Io(message),
        StoreError::Database(message) => JobStoreError::Database(message),
        StoreError::Corrupt(message) => JobStoreError::Corrupt(message),
        StoreError::Residue(message) => JobStoreError::Residue(message),
        StoreError::UnknownSession => JobStoreError::UnknownJob,
    }
}

/// Converts an I/O error.
///
/// # Arguments
/// * `error` - The I/O error.
///
/// # Returns
/// The job store failure.
fn io_failure(error: io::Error) -> JobStoreError {
    JobStoreError::Io(error.to_string())
}

/// Converts a count or size to a stored integer.
///
/// # Arguments
/// * `value` - The value.
///
/// # Returns
/// The value, saturated.
fn int(value: impl TryInto<i64>) -> i64 {
    value.try_into().unwrap_or(i64::MAX)
}

/// Splits a schedule into its stored columns.
///
/// # Arguments
/// * `schedule` - The schedule.
///
/// # Returns
/// The kind, the value and the anchor.
fn schedule_columns(schedule: &Schedule) -> (&'static str, String, Option<i64>) {
    match schedule {
        Schedule::Off => ("off", String::new(), None),
        Schedule::Cron(text) => ("cron", text.clone(), None),
        Schedule::Every(every) => {
            let kind = match every.unit {
                Unit::Minutes => "minutes",
                Unit::Hours => "hours",
                Unit::Days => "days",
            };
            (kind, every.amount.to_string(), Some(every.anchor_ms))
        }
    }
}

/// Rebuilds a schedule from its stored columns.
///
/// # Arguments
/// * `kind` - The stored kind.
/// * `value` - The amount or the cron text.
/// * `anchor` - The anchor of an interval.
///
/// # Returns
/// The schedule; unreadable values read as off.
fn schedule_of(kind: &str, value: String, anchor: Option<i64>) -> Schedule {
    let unit = match kind {
        "cron" => return Schedule::Cron(value),
        "minutes" => Unit::Minutes,
        "hours" => Unit::Hours,
        "days" => Unit::Days,
        _ => return Schedule::Off,
    };
    match value.parse() {
        Ok(amount) => Schedule::Every(Every {
            amount,
            unit,
            anchor_ms: anchor.unwrap_or(0),
        }),
        Err(_) => Schedule::Off,
    }
}

/// Splits a policy into its stored columns.
///
/// # Arguments
/// * `policy` - The policy.
///
/// # Returns
/// The name and the retry count.
fn policy_columns(policy: Policy) -> (&'static str, i64) {
    match policy {
        Policy::Stop => ("stop", 0),
        Policy::Continue => ("continue", 0),
        Policy::Retry(count) => ("retry", i64::from(count)),
    }
}

/// Rebuilds a policy from its stored columns.
///
/// # Arguments
/// * `name` - The stored name.
/// * `retries` - The retry count.
///
/// # Returns
/// The policy; unknown names read as stop.
fn policy_of(name: &str, retries: i64) -> Policy {
    match name {
        "continue" => Policy::Continue,
        "retry" => Policy::Retry(u8::try_from(retries).unwrap_or(1)),
        _ => Policy::Stop,
    }
}

/// Names a step state for storage.
///
/// # Arguments
/// * `state` - The state.
///
/// # Returns
/// Its stored name.
fn step_state_name(state: StepState) -> &'static str {
    match state {
        StepState::Ok => "ok",
        StepState::Failed => "failed",
        StepState::Stopped => "stopped",
        StepState::NotRun => "not_run",
    }
}

/// Reads a stored step state.
///
/// # Arguments
/// * `name` - The stored name.
///
/// # Returns
/// The state; unknown names read as not run.
fn step_state_of(name: &str) -> StepState {
    match name {
        "ok" => StepState::Ok,
        "failed" => StepState::Failed,
        "stopped" => StepState::Stopped,
        _ => StepState::NotRun,
    }
}

/// Splits an outcome into its stored columns.
///
/// # Arguments
/// * `outcome` - How the run ended.
///
/// # Returns
/// The outcome name, the step it names and the reason it carries.
fn outcome_columns(outcome: &Outcome) -> (&'static str, Option<i64>, Option<&str>) {
    match outcome {
        Outcome::Succeeded => ("succeeded", None, None),
        Outcome::CompletedWithFailures => ("completed_with_failures", None, None),
        Outcome::Failed { step } => ("failed", Some(int(*step)), None),
        Outcome::Stopped { step } => ("stopped", Some(int(*step)), None),
        Outcome::CouldNotStart { step, reason } => {
            ("could_not_start", Some(int(*step)), Some(reason.as_str()))
        }
    }
}

/// Rebuilds an outcome from its stored columns.
///
/// # Arguments
/// * `name` - The outcome name.
/// * `step` - The step it names.
/// * `reason` - The reason it carries.
///
/// # Returns
/// The outcome, or `None` for an unknown name.
fn outcome_of(name: &str, step: Option<i64>, reason: Option<String>) -> Option<Outcome> {
    let step = usize::try_from(step.unwrap_or(0)).unwrap_or(0);
    Some(match name {
        "succeeded" => Outcome::Succeeded,
        "completed_with_failures" => Outcome::CompletedWithFailures,
        "failed" => Outcome::Failed { step },
        "stopped" => Outcome::Stopped { step },
        "could_not_start" => Outcome::CouldNotStart {
            step,
            reason: reason.unwrap_or_default(),
        },
        _ => return None,
    })
}

/// Names a skip reason for storage.
///
/// # Arguments
/// * `reason` - The reason.
///
/// # Returns
/// Its stored name.
fn skip_name(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::Closed => "closed",
        SkipReason::Asleep => "asleep",
        SkipReason::Busy => "busy",
    }
}

/// Reads a run summary from a row selected with `RUN_COLUMNS`.
///
/// # Arguments
/// * `row` - The row.
///
/// # Returns
/// The summary, or `None` when a column is malformed.
fn run_summary(row: &Row<'_>) -> Option<RunSummary> {
    let status = match row.text(3).as_str() {
        "running" => RunStatus::Running,
        "interrupted" => RunStatus::Interrupted,
        "skipped" => RunStatus::Skipped {
            reason: match row.opt_text(6).as_deref() {
                Some("asleep") => SkipReason::Asleep,
                Some("busy") => SkipReason::Busy,
                _ => SkipReason::Closed,
            },
            count: u32::try_from(row.int(7)).unwrap_or(0),
        },
        "finished" => RunStatus::Finished(outcome_of(
            &row.opt_text(4)?,
            row.opt_int(5),
            row.opt_text(6),
        )?),
        _ => return None,
    };
    Some(RunSummary {
        uid: RunUid::parse(&row.text(0))?,
        job: JobUid::parse(&row.text(1))?,
        trigger: if row.text(2) == "scheduled" {
            Trigger::Scheduled
        } else {
            Trigger::Manual
        },
        status,
        started_ms: row.int(8),
        finished_ms: row.opt_int(9),
        bytes: u64::try_from(row.int(10)).unwrap_or(0),
    })
}

impl SqliteStore {
    /// Returns a run's folder.
    ///
    /// # Arguments
    /// * `uid` - The run.
    ///
    /// # Returns
    /// `<root>/job-runs/<uid>`.
    pub fn run_dir(&self, uid: &RunUid) -> PathBuf {
        self.root.join(RUNS_DIR).join(uid.to_string())
    }

    /// Finds a job's row id.
    ///
    /// # Arguments
    /// * `uid` - The job.
    ///
    /// # Returns
    /// The id of a job that is not being deleted.
    ///
    /// # Errors
    /// `UnknownJob` when there is none.
    fn job_id(&self, uid: &JobUid) -> Result<i64, JobStoreError> {
        let text = uid.to_string();
        self.connection
            .query_int(
                "SELECT id FROM jobs WHERE uid = ?1 AND state = 'live'",
                &[Value::Text(&text)],
            )?
            .ok_or(JobStoreError::UnknownJob)
    }

    /// Finds a run's row id.
    ///
    /// # Arguments
    /// * `uid` - The run.
    ///
    /// # Returns
    /// The id of a run that is not being deleted.
    ///
    /// # Errors
    /// `UnknownRun` when there is none.
    fn run_id(&self, uid: &RunUid) -> Result<i64, JobStoreError> {
        let text = uid.to_string();
        self.connection
            .query_int(
                "SELECT id FROM job_runs WHERE uid = ?1 AND state != 'deleting'",
                &[Value::Text(&text)],
            )?
            .ok_or(JobStoreError::UnknownRun)
    }

    /// Lists run rows matching a condition.
    ///
    /// # Arguments
    /// * `condition` - A `WHERE` clause over `job_runs`.
    /// * `params` - Its parameters.
    ///
    /// # Returns
    /// Row id and run id of each match.
    ///
    /// # Errors
    /// Returns the database failure.
    fn run_rows(
        &self,
        condition: &str,
        params: &[Value<'_>],
    ) -> Result<Vec<(i64, RunUid)>, JobStoreError> {
        Ok(self
            .connection
            .query(
                &format!("SELECT id, uid FROM job_runs WHERE {condition}"),
                params,
                |row| RunUid::parse(&row.text(1)).map(|uid| (row.int(0), uid)),
            )?
            .into_iter()
            .flatten()
            .collect())
    }

    /// Lists run summaries matching a condition, newest first.
    ///
    /// # Arguments
    /// * `condition` - A `WHERE` clause over `job_runs r` joined with `jobs j`.
    /// * `params` - Its parameters.
    ///
    /// # Returns
    /// The summaries.
    ///
    /// # Errors
    /// Returns the database failure.
    fn run_summaries(
        &self,
        condition: &str,
        params: &[Value<'_>],
    ) -> Result<Vec<RunSummary>, JobStoreError> {
        Ok(self
            .connection
            .query(
                &format!("SELECT {RUN_COLUMNS} FROM job_runs r JOIN jobs j ON j.id = r.job_id WHERE r.state != 'deleting' AND {condition} ORDER BY r.started DESC, r.id DESC"),
                params,
                run_summary,
            )?
            .into_iter()
            .flatten()
            .collect())
    }

    /// Writes a job's steps, variables and environment, replacing the old ones.
    ///
    /// # Arguments
    /// * `id` - The job's row id.
    /// * `job` - The job.
    ///
    /// # Errors
    /// Returns the database failure.
    fn write_parts(&self, id: i64, job: &Job) -> Result<(), JobStoreError> {
        for table in ["job_steps", "job_variables", "job_env"] {
            self.connection.execute(
                &format!("DELETE FROM {table} WHERE job_id = ?1"),
                &[Value::Int(id)],
            )?;
        }
        for (position, step) in job.steps.iter().enumerate() {
            let (policy, retries) = policy_columns(step.policy);
            self.connection.execute(
                "INSERT INTO job_steps (job_id, position, command, policy, retries) VALUES (?1, ?2, ?3, ?4, ?5)",
                &[
                    Value::Int(id),
                    Value::Int(int(position)),
                    Value::Text(&step.command),
                    Value::Text(policy),
                    Value::Int(retries),
                ],
            )?;
        }
        for (position, variable) in job.variables.iter().enumerate() {
            let keep = |value: &Option<String>| {
                if variable.secret { None } else { value.clone() }
            };
            let (default, last) = (keep(&variable.default), keep(&variable.last));
            self.connection.execute(
                "INSERT OR REPLACE INTO job_variables (job_id, position, name, default_value, secret, last_value) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                &[
                    Value::Int(id),
                    Value::Int(int(position)),
                    Value::Text(&variable.name),
                    Value::from(default.as_deref()),
                    Value::Int(i64::from(variable.secret)),
                    Value::from(last.as_deref()),
                ],
            )?;
        }
        for (position, env) in job.env.iter().enumerate() {
            self.connection.execute(
                "INSERT INTO job_env (job_id, position, name, value) VALUES (?1, ?2, ?3, ?4)",
                &[
                    Value::Int(id),
                    Value::Int(int(position)),
                    Value::Text(&env.name),
                    Value::Text(&env.value),
                ],
            )?;
        }
        Ok(())
    }

    /// Reads a job's steps, variables and environment.
    ///
    /// # Arguments
    /// * `id` - The job's row id.
    /// * `job` - The job read from its row, filled in place.
    ///
    /// # Errors
    /// Returns the database failure.
    fn read_parts(&self, id: i64, job: &mut Job) -> Result<(), JobStoreError> {
        job.steps = self.connection.query(
            "SELECT command, policy, retries FROM job_steps WHERE job_id = ?1 ORDER BY position",
            &[Value::Int(id)],
            |row| Step {
                command: row.text(0),
                policy: policy_of(&row.text(1), row.int(2)),
            },
        )?;
        job.variables = self.connection.query(
            "SELECT name, default_value, secret, last_value FROM job_variables WHERE job_id = ?1 ORDER BY position",
            &[Value::Int(id)],
            |row| Variable {
                name: row.text(0),
                default: row.opt_text(1),
                secret: row.int(2) != 0,
                last: row.opt_text(3),
            },
        )?;
        job.env = self.connection.query(
            "SELECT name, value FROM job_env WHERE job_id = ?1 ORDER BY position",
            &[Value::Int(id)],
            |row| EnvVar {
                name: row.text(0),
                value: row.text(1),
            },
        )?;
        Ok(())
    }

    /// Picks the segment a run's next frame goes to, rotating at 1 MB.
    ///
    /// # Arguments
    /// * `uid` - The run.
    /// * `frame` - The frame size.
    ///
    /// # Returns
    /// The segment number.
    fn run_segment(&self, uid: &RunUid, frame: u64) -> u32 {
        let mut cursors = self.run_cursors.borrow_mut();
        let cursor = cursors.entry(*uid).or_insert_with(|| {
            fs::read_dir(self.run_dir(uid))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|file| {
                    let number = file.file_name().to_str().and_then(segment_number)?;
                    Some((number, file.metadata().ok()?.len()))
                })
                .max()
                .unwrap_or((1, 0))
        });
        if cursor.1 != 0 && cursor.1 + frame > ROTATE_AT {
            *cursor = (cursor.0 + 1, 0);
        }
        cursor.0
    }

    /// Records bytes added to a run's current segment.
    ///
    /// # Arguments
    /// * `uid` - The run.
    /// * `added` - Bytes written.
    fn grow_run(&self, uid: &RunUid, added: u64) {
        if let Some(cursor) = self.run_cursors.borrow_mut().get_mut(uid) {
            cursor.1 += added;
        }
    }

    /// Moves a run's folder to the trash, replacing an older copy there.
    ///
    /// # Arguments
    /// * `uid` - The run.
    ///
    /// # Errors
    /// Returns the I/O error.
    fn run_to_trash(&self, uid: &RunUid) -> Result<(), JobStoreError> {
        self.run_cursors.borrow_mut().remove(uid);
        let folder = self.run_dir(uid);
        if fs::symlink_metadata(&folder).is_err() {
            return Ok(());
        }
        let trash = self.root.join(TRASH_DIR).join(uid.to_string());
        if fs::symlink_metadata(&trash).is_ok() {
            remove_path(&trash).map_err(io_failure)?;
        }
        fs::rename(&folder, &trash).map_err(io_failure)
    }

    /// Deletes rows by the delete protocol: mark, move folders to the trash, delete, compact, empty, verify.
    ///
    /// # Arguments
    /// * `job` - A job row to delete with all its runs, if any.
    /// * `runs` - Run rows and ids to delete.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// `Residue` when anything is left, else the storage failure.
    fn remove_rows(&self, job: Option<i64>, runs: &[(i64, RunUid)]) -> Result<u64, JobStoreError> {
        if job.is_none() && runs.is_empty() {
            return Ok(0);
        }
        let before = self.index_bytes();
        self.connection.transaction(|| {
            if let Some(id) = job {
                self.connection.execute(
                    "UPDATE jobs SET state = 'deleting' WHERE id = ?1",
                    &[Value::Int(id)],
                )?;
            }
            for (id, _) in runs {
                self.connection.execute(
                    "UPDATE job_runs SET state = 'deleting' WHERE id = ?1",
                    &[Value::Int(*id)],
                )?;
            }
            Ok::<_, JobStoreError>(())
        })?;
        for (_, uid) in runs {
            self.run_to_trash(uid)?;
        }
        self.connection.transaction(|| {
            for (id, _) in runs {
                self.connection
                    .execute("DELETE FROM job_runs WHERE id = ?1", &[Value::Int(*id)])?;
            }
            if let Some(id) = job {
                self.connection
                    .execute("DELETE FROM jobs WHERE id = ?1", &[Value::Int(id)])?;
            }
            Ok::<_, JobStoreError>(())
        })?;
        self.compact().map_err(from_store)?;
        let freed = self.empty_trash().map_err(from_store)?;
        self.verify_removed(job, runs)?;
        Ok(freed + before.saturating_sub(self.index_bytes()))
    }

    /// Checks that deleted jobs and runs left nothing behind.
    ///
    /// # Arguments
    /// * `job` - The deleted job row, if any.
    /// * `runs` - The deleted run rows and ids.
    ///
    /// # Errors
    /// `Residue` naming what was found.
    fn verify_removed(
        &self,
        job: Option<i64>,
        runs: &[(i64, RunUid)],
    ) -> Result<(), JobStoreError> {
        if let Some(id) = job {
            let rows = self
                .connection
                .query_int(
                    "SELECT (SELECT COUNT(*) FROM jobs WHERE id = ?1) + (SELECT COUNT(*) FROM job_steps WHERE job_id = ?1) + (SELECT COUNT(*) FROM job_variables WHERE job_id = ?1) + (SELECT COUNT(*) FROM job_env WHERE job_id = ?1) + (SELECT COUNT(*) FROM job_runs WHERE job_id = ?1)",
                    &[Value::Int(id)],
                )?
                .unwrap_or(0);
            if rows != 0 {
                return Err(JobStoreError::Residue("rows of a deleted job".to_string()));
            }
        }
        for (id, uid) in runs {
            if fs::symlink_metadata(self.run_dir(uid)).is_ok()
                || fs::symlink_metadata(self.root.join(TRASH_DIR).join(uid.to_string())).is_ok()
            {
                return Err(JobStoreError::Residue(format!("folder of run {uid}")));
            }
            let rows = self
                .connection
                .query_int(
                    "SELECT (SELECT COUNT(*) FROM job_runs WHERE id = ?1) + (SELECT COUNT(*) FROM job_run_steps WHERE run_id = ?1)",
                    &[Value::Int(*id)],
                )?
                .unwrap_or(0);
            if rows != 0 {
                return Err(JobStoreError::Residue(format!("rows of run {uid}")));
            }
        }
        let free = self.freelist().map_err(from_store)?;
        if free != 0 {
            return Err(JobStoreError::Residue(format!("{free} free pages")));
        }
        let wal = self.wal_bytes();
        if wal != 0 {
            return Err(JobStoreError::Residue(format!("{wal} WAL bytes")));
        }
        Ok(())
    }

    /// Drops output references whose segment file is gone and recounts each run's bytes.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn repair_run_output(&self) -> Result<(), JobStoreError> {
        for (id, uid) in self.run_rows("state != 'deleting'", &[])? {
            let segments = self.connection.query(
                "SELECT DISTINCT segment FROM job_run_steps WHERE run_id = ?1 AND segment IS NOT NULL",
                &[Value::Int(id)],
                |row| u32::try_from(row.int(0)).unwrap_or(0),
            )?;
            for segment in segments {
                if !self.run_dir(&uid).join(segment_name(segment)).is_file() {
                    self.connection.execute(
                        "UPDATE job_run_steps SET segment = NULL, offset = NULL, length = NULL WHERE run_id = ?1 AND segment = ?2",
                        &[Value::Int(id), Value::Int(i64::from(segment))],
                    )?;
                }
            }
            let bytes = tree_size(&self.run_dir(&uid));
            self.connection.execute(
                "UPDATE job_runs SET bytes = ?2 WHERE id = ?1",
                &[Value::Int(id), Value::Int(int(bytes))],
            )?;
        }
        Ok(())
    }
}

impl JobStore for SqliteStore {
    fn jobs(&self) -> Result<Vec<Job>, JobStoreError> {
        let rows = self.connection.query(
            &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE state = 'live' ORDER BY id"),
            &[],
            |row| {
                let uid = JobUid::parse(&row.text(1))?;
                Some((
                    row.int(0),
                    Job {
                        uid,
                        name: row.text(2),
                        description: row.text(3),
                        steps: Vec::new(),
                        variables: Vec::new(),
                        env: Vec::new(),
                        cwd: row.text(4),
                        mode: if row.text(5) == "background" {
                            Mode::Background
                        } else {
                            Mode::Visible
                        },
                        schedule: schedule_of(&row.text(6), row.text(7), row.opt_int(8)),
                        created_ms: row.int(9),
                        updated_ms: row.int(10),
                    },
                ))
            },
        )?;
        let mut jobs = Vec::new();
        for (id, mut job) in rows.into_iter().flatten() {
            self.read_parts(id, &mut job)?;
            jobs.push(job);
        }
        Ok(jobs)
    }

    fn save(&mut self, job: &Job) -> Result<(), JobStoreError> {
        let uid = job.uid.to_string();
        let (kind, value, anchor) = schedule_columns(&job.schedule);
        let mode = match job.mode {
            Mode::Visible => "visible",
            Mode::Background => "background",
        };
        self.connection.transaction(|| {
            self.connection.execute(
                "INSERT INTO jobs (uid, name, description, cwd, mode, schedule_kind, schedule_value, schedule_anchor, created, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT(uid) DO UPDATE SET name = excluded.name, description = excluded.description, cwd = excluded.cwd, mode = excluded.mode, schedule_kind = excluded.schedule_kind, schedule_value = excluded.schedule_value, schedule_anchor = excluded.schedule_anchor, created = excluded.created, updated = excluded.updated WHERE jobs.state = 'live'",
                &[
                    Value::Text(&uid),
                    Value::Text(&job.name),
                    Value::Text(&job.description),
                    Value::Text(&job.cwd),
                    Value::Text(mode),
                    Value::Text(kind),
                    Value::Text(&value),
                    Value::from(anchor),
                    Value::Int(job.created_ms),
                    Value::Int(job.updated_ms),
                ],
            )?;
            let id = self.job_id(&job.uid)?;
            self.write_parts(id, job)
        })
    }

    fn delete(&mut self, uid: &JobUid) -> Result<u64, JobStoreError> {
        let id = self.job_id(uid)?;
        let runs = self.run_rows("job_id = ?1", &[Value::Int(id)])?;
        self.remove_rows(Some(id), &runs)
    }

    fn remember_values(
        &mut self,
        uid: &JobUid,
        values: &[(String, String)],
    ) -> Result<(), JobStoreError> {
        let id = self.job_id(uid)?;
        self.connection.transaction(|| {
            for (name, value) in values {
                self.connection.execute(
                    "UPDATE job_variables SET last_value = ?3 WHERE job_id = ?1 AND name = ?2 AND secret = 0",
                    &[Value::Int(id), Value::Text(name), Value::Text(value)],
                )?;
            }
            Ok::<_, JobStoreError>(())
        })
    }

    fn start_run(&mut self, run: &NewRun) -> Result<(), JobStoreError> {
        let job = self.job_id(&run.job)?;
        let uid = run.uid.to_string();
        let trigger = match run.trigger {
            Trigger::Manual => "manual",
            Trigger::Scheduled => "scheduled",
        };
        self.connection.execute(
            "INSERT INTO job_runs (uid, job_id, trigger, state, started) VALUES (?1, ?2, ?3, 'running', ?4)",
            &[
                Value::Text(&uid),
                Value::Int(job),
                Value::Text(trigger),
                Value::Int(run.started_ms),
            ],
        )?;
        Ok(())
    }

    fn record_step(
        &mut self,
        run: &RunUid,
        step: &StepRecord,
        frame: Option<&[u8]>,
    ) -> Result<u64, JobStoreError> {
        let id = self.run_id(run)?;
        let mut added = 0;
        let place = match frame {
            Some(block) => {
                let frame = encode_frame(block);
                let segment = self.run_segment(run, frame.len() as u64);
                let folder = self.run_dir(run);
                private_dir(&folder).map_err(io_failure)?;
                let (offset, bytes) = append_frame(&folder.join(segment_name(segment)), &frame)
                    .map_err(io_failure)?;
                self.grow_run(run, bytes);
                added = bytes;
                Some((segment, offset, frame.len() as u64))
            }
            None => None,
        };
        let StepResult {
            step: index,
            attempt,
            exit,
            state,
        } = step.result;
        let bytes = self.connection.transaction(|| {
            self.connection.execute(
                "INSERT INTO job_run_steps (run_id, seq, step, attempt, command, exit, state, started, duration, segment, offset, length) VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM job_run_steps WHERE run_id = ?1), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                &[
                    Value::Int(id),
                    Value::Int(int(index)),
                    Value::Int(i64::from(attempt)),
                    Value::Text(&step.command),
                    Value::from(exit.map(i64::from)),
                    Value::Text(step_state_name(state)),
                    Value::from(step.started_ms),
                    Value::from(step.duration_ms),
                    Value::from(place.map(|(segment, _, _)| i64::from(segment))),
                    Value::from(place.map(|(_, offset, _)| int(offset))),
                    Value::from(place.map(|(_, _, length)| int(length))),
                ],
            )?;
            self.connection.execute(
                "UPDATE job_runs SET bytes = bytes + ?2 WHERE id = ?1",
                &[Value::Int(id), Value::Int(int(added))],
            )?;
            Ok::<_, JobStoreError>(
                self.connection
                    .query_int("SELECT bytes FROM job_runs WHERE id = ?1", &[Value::Int(id)])?,
            )
        })?;
        Ok(bytes
            .and_then(|bytes| u64::try_from(bytes).ok())
            .unwrap_or(0))
    }

    fn finish_run(
        &mut self,
        run: &RunUid,
        outcome: &Outcome,
        finished_ms: i64,
    ) -> Result<(), JobStoreError> {
        let id = self.run_id(run)?;
        let (name, step, reason) = outcome_columns(outcome);
        self.connection.execute(
            "UPDATE job_runs SET state = 'finished', outcome = ?2, step = ?3, reason = ?4, finished = ?5 WHERE id = ?1",
            &[
                Value::Int(id),
                Value::Text(name),
                Value::from(step),
                Value::from(reason),
                Value::Int(finished_ms),
            ],
        )?;
        Ok(())
    }

    fn skip_run(&mut self, skipped: &Skipped) -> Result<(), JobStoreError> {
        let job = self.job_id(&skipped.job)?;
        let reason = skip_name(skipped.reason);
        let newest = self.connection.query_int(
            "SELECT id FROM job_runs WHERE id = (SELECT id FROM job_runs WHERE job_id = ?1 AND state != 'deleting' ORDER BY started DESC, id DESC LIMIT 1) AND state = 'skipped' AND reason = ?2",
            &[Value::Int(job), Value::Text(reason)],
        )?;
        if let Some(id) = newest {
            self.connection.execute(
                "UPDATE job_runs SET skipped = MIN(skipped + ?2, ?3), finished = MAX(finished, ?4) WHERE id = ?1",
                &[
                    Value::Int(id),
                    Value::Int(i64::from(skipped.count)),
                    Value::Int(i64::from(MAX_MISSED)),
                    Value::Int(skipped.at_ms),
                ],
            )?;
            return Ok(());
        }
        let uid = skipped.uid.to_string();
        self.connection.execute(
            "INSERT INTO job_runs (uid, job_id, trigger, state, reason, skipped, started, finished) VALUES (?1, ?2, 'scheduled', 'skipped', ?3, ?4, ?5, ?5)",
            &[
                Value::Text(&uid),
                Value::Int(job),
                Value::Text(reason),
                Value::Int(i64::from(skipped.count)),
                Value::Int(skipped.at_ms),
            ],
        )?;
        Ok(())
    }

    fn runs(&self, job: &JobUid) -> Result<Vec<RunSummary>, JobStoreError> {
        let text = job.to_string();
        self.run_summaries("j.uid = ?1", &[Value::Text(&text)])
    }

    fn run(&self, uid: &RunUid) -> Result<Option<StoredRun>, JobStoreError> {
        let text = uid.to_string();
        let Some(summary) = self
            .run_summaries("r.uid = ?1", &[Value::Text(&text)])?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let id = self.run_id(uid)?;
        let folder = self.run_dir(uid);
        let steps = self.connection.query(
            &format!("SELECT {STEP_COLUMNS} FROM job_run_steps WHERE run_id = ?1 ORDER BY seq"),
            &[Value::Int(id)],
            |row| {
                let record = StepRecord {
                    result: StepResult {
                        step: usize::try_from(row.int(0)).unwrap_or(0),
                        attempt: u8::try_from(row.int(1)).unwrap_or(0),
                        exit: row.opt_int(3).and_then(|code| i32::try_from(code).ok()),
                        state: step_state_of(&row.text(4)),
                    },
                    command: row.text(2),
                    started_ms: row.opt_int(5),
                    duration_ms: row.opt_int(6),
                };
                let place = (row.opt_int(7), row.opt_int(8), row.opt_int(9));
                (record, place)
            },
        )?;
        let steps = steps
            .into_iter()
            .map(|(record, place)| {
                let output = match place {
                    (Some(segment), Some(offset), Some(length)) => read_frame(
                        &folder.join(segment_name(u32::try_from(segment).unwrap_or(0))),
                        u64::try_from(offset).unwrap_or(0),
                        u64::try_from(length).unwrap_or(0),
                    )
                    .unwrap_or_default(),
                    _ => Vec::new(),
                };
                (record, output)
            })
            .collect();
        Ok(Some(StoredRun { summary, steps }))
    }

    fn delete_runs(&mut self, uids: &[RunUid]) -> Result<u64, JobStoreError> {
        let mut targets = Vec::new();
        for uid in uids.iter().collect::<BTreeSet<_>>() {
            match self.run_id(uid) {
                Ok(id) => targets.push((id, *uid)),
                Err(JobStoreError::UnknownRun) => {}
                Err(error) => return Err(error),
            }
        }
        self.remove_rows(None, &targets)
    }

    fn clear_runs(&mut self, job: &JobUid) -> Result<u64, JobStoreError> {
        let id = self.job_id(job)?;
        let targets = self.run_rows(
            "job_id = ?1 AND state NOT IN ('running', 'deleting')",
            &[Value::Int(id)],
        )?;
        self.remove_rows(None, &targets)
    }

    fn trim_runs(&mut self, now_ms: i64) -> Result<u64, JobStoreError> {
        let summaries = self.run_summaries("1 = 1", &[])?;
        let doomed = expired(&summaries, now_ms);
        self.delete_runs(&doomed)
    }

    fn reconcile_runs(&mut self) -> Result<(), JobStoreError> {
        self.run_cursors.borrow_mut().clear();
        private_dir(&self.root.join(RUNS_DIR)).map_err(io_failure)?;
        let deleting_jobs =
            self.connection
                .query("SELECT id FROM jobs WHERE state = 'deleting'", &[], |row| {
                    row.int(0)
                })?;
        let mut doomed = self.run_rows("state = 'deleting'", &[])?;
        for job in &deleting_jobs {
            doomed.extend(self.run_rows("job_id = ?1", &[Value::Int(*job)])?);
        }
        for (_, uid) in &doomed {
            self.run_to_trash(uid)?;
        }
        self.connection.transaction(|| {
            for (id, _) in &doomed {
                self.connection
                    .execute("DELETE FROM job_runs WHERE id = ?1", &[Value::Int(*id)])?;
            }
            for job in &deleting_jobs {
                self.connection
                    .execute("DELETE FROM jobs WHERE id = ?1", &[Value::Int(*job)])?;
            }
            self.connection.execute(
                "UPDATE job_runs SET state = 'interrupted' WHERE state = 'running'",
                &[],
            )?;
            Ok::<_, JobStoreError>(())
        })?;
        self.empty_trash().map_err(from_store)?;
        let known: BTreeSet<String> = self
            .run_rows("1 = 1", &[])?
            .into_iter()
            .map(|(_, uid)| uid.to_string())
            .collect();
        for entry in fs::read_dir(self.root.join(RUNS_DIR))
            .map_err(io_failure)?
            .flatten()
        {
            if !known.contains(&*entry.file_name().to_string_lossy()) {
                remove_path(&entry.path()).map_err(io_failure)?;
            }
        }
        self.repair_run_output()?;
        self.compact().map_err(from_store)
    }

    fn meta(&self, key: &str) -> Result<Option<String>, JobStoreError> {
        Ok(self
            .connection
            .query(
                "SELECT value FROM meta WHERE key = ?1",
                &[Value::Text(key)],
                |row| row.text(0),
            )?
            .into_iter()
            .next())
    }

    fn set_meta(&mut self, key: &str, value: &str) -> Result<(), JobStoreError> {
        self.connection.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            &[Value::Text(key), Value::Text(value)],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::INDEX_FILE;
    use crate::sqlite::Connection;

    fn job(seed: u8) -> Job {
        Job {
            uid: JobUid::from_bytes([seed; 16]),
            name: format!("job {seed}"),
            description: String::new(),
            steps: vec![Step::new("true")],
            variables: Vec::new(),
            env: Vec::new(),
            cwd: String::new(),
            mode: Mode::Visible,
            schedule: Schedule::Off,
            created_ms: 1,
            updated_ms: 1,
        }
    }

    fn version(store: &SqliteStore) -> Option<i64> {
        store
            .connection
            .query_int("PRAGMA user_version", &[])
            .unwrap()
    }

    #[test]
    fn a_version_two_index_gains_the_job_tables_and_a_newer_one_is_refused() {
        let root = std::env::temp_dir().join(format!("rustle-jobs-schema-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        {
            let store = SqliteStore::open(&root).unwrap();
            assert_eq!(version(&store), Some(3));
        }
        let index = root.join(INDEX_FILE);
        Connection::open(&index)
            .unwrap()
            .batch("DROP TABLE job_run_steps; DROP TABLE job_runs; DROP TABLE job_env; DROP TABLE job_variables; DROP TABLE job_steps; DROP TABLE jobs; DROP TABLE meta; PRAGMA user_version = 2;")
            .unwrap();
        let mut store = SqliteStore::open(&root).unwrap();
        assert_eq!(version(&store), Some(3));
        store.save(&job(1)).unwrap();
        assert_eq!(store.jobs().unwrap(), vec![job(1)]);
        drop(store);
        Connection::open(&index)
            .unwrap()
            .batch("PRAGMA user_version = 4;")
            .unwrap();
        assert!(SqliteStore::open(&root).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_interrupted_job_delete_is_finished_by_the_reconciler() {
        let root =
            std::env::temp_dir().join(format!("rustle-jobs-reconcile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut store = SqliteStore::open(&root).unwrap();
        store.save(&job(1)).unwrap();
        store.save(&job(2)).unwrap();
        let run = RunUid::from_bytes([9; 16]);
        store
            .start_run(&NewRun {
                uid: run,
                job: job(1).uid,
                trigger: Trigger::Manual,
                started_ms: 5,
            })
            .unwrap();
        store
            .record_step(
                &run,
                &StepRecord {
                    result: StepResult {
                        step: 0,
                        attempt: 0,
                        exit: Some(0),
                        state: StepState::Ok,
                    },
                    command: "true".to_string(),
                    started_ms: Some(5),
                    duration_ms: Some(1),
                },
                Some(b"output"),
            )
            .unwrap();
        store
            .connection
            .batch("UPDATE jobs SET state = 'deleting' WHERE name = 'job 1'; UPDATE job_runs SET state = 'deleting';")
            .unwrap();
        store.reconcile_runs().unwrap();
        assert_eq!(store.jobs().unwrap(), vec![job(2)]);
        assert!(!store.run_dir(&run).exists());
        let rows = store
            .connection
            .query_int("SELECT (SELECT COUNT(*) FROM job_runs) + (SELECT COUNT(*) FROM job_run_steps) + (SELECT COUNT(*) FROM job_steps WHERE job_id NOT IN (SELECT id FROM jobs))", &[])
            .unwrap();
        assert_eq!(rows, Some(0));
        drop(store);
        fs::remove_dir_all(&root).unwrap();
    }
}
