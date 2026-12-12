use crate::ids::{JobUid, RunUid};
use crate::model::Job;
use crate::record::{JobStoreError, NewRun, RunSummary, Skipped, StepRecord, StoredRun};
use crate::run::Outcome;

pub trait JobStore {
    /// Lists every saved job.
    ///
    /// # Returns
    /// The jobs, in no particular order.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn jobs(&self) -> Result<Vec<Job>, JobStoreError>;

    /// Inserts a job or replaces the one with the same uid, steps and environment included.
    ///
    /// # Arguments
    /// * `job` - The job.
    ///
    /// # Errors
    /// Returns the storage failure; nothing is changed then.
    fn save(&mut self, job: &Job) -> Result<(), JobStoreError>;

    /// Deletes a job and every run of it so that none of their data is left in Rustle's files.
    ///
    /// # Arguments
    /// * `uid` - The job.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// `UnknownJob`, `Residue` when data is left, else the storage failure.
    fn delete(&mut self, uid: &JobUid) -> Result<u64, JobStoreError>;

    /// Remembers the last values typed for the job's non-secret variables.
    ///
    /// # Arguments
    /// * `uid` - The job.
    /// * `values` - Name and value pairs; names the job does not have are ignored.
    ///
    /// # Errors
    /// `UnknownJob`, else the storage failure.
    fn remember_values(
        &mut self,
        uid: &JobUid,
        values: &[(String, String)],
    ) -> Result<(), JobStoreError>;

    /// Adds a run, marked running.
    ///
    /// # Arguments
    /// * `run` - Its id, job, trigger and start time.
    ///
    /// # Errors
    /// `UnknownJob`, else the storage failure.
    fn start_run(&mut self, run: &NewRun) -> Result<(), JobStoreError>;

    /// Appends one step attempt to a run, with its encoded output.
    ///
    /// # Arguments
    /// * `run` - The run.
    /// * `step` - The attempt's result, command and times.
    /// * `frame` - The encoded block, or `None` when no output is kept.
    ///
    /// # Returns
    /// The run's stored bytes afterwards.
    ///
    /// # Errors
    /// `UnknownRun`, else the storage failure.
    fn record_step(
        &mut self,
        run: &RunUid,
        step: &StepRecord,
        frame: Option<&[u8]>,
    ) -> Result<u64, JobStoreError>;

    /// Marks a run finished.
    ///
    /// # Arguments
    /// * `run` - The run.
    /// * `outcome` - How it ended.
    /// * `finished_ms` - When it ended.
    ///
    /// # Errors
    /// `UnknownRun`, else the storage failure.
    fn finish_run(
        &mut self,
        run: &RunUid,
        outcome: &Outcome,
        finished_ms: i64,
    ) -> Result<(), JobStoreError>;

    /// Logs skipped scheduled runs, adding to the job's newest entry when it was skipped alike.
    ///
    /// # Arguments
    /// * `skipped` - The job, the reason, how many fires and when.
    ///
    /// # Errors
    /// `UnknownJob`, else the storage failure.
    fn skip_run(&mut self, skipped: &Skipped) -> Result<(), JobStoreError>;

    /// Lists a job's runs.
    ///
    /// # Arguments
    /// * `job` - The job.
    ///
    /// # Returns
    /// Newest first.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn runs(&self, job: &JobUid) -> Result<Vec<RunSummary>, JobStoreError>;

    /// Reads a run with its step attempts and their encoded output.
    ///
    /// # Arguments
    /// * `uid` - The run.
    ///
    /// # Returns
    /// The run, or `None` when it does not exist; unreadable output is left out.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn run(&self, uid: &RunUid) -> Result<Option<StoredRun>, JobStoreError>;

    /// Deletes runs so that none of their data is left in Rustle's files.
    ///
    /// # Arguments
    /// * `uids` - The runs; unknown ones are skipped.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// `Residue` when data is left, else the storage failure.
    fn delete_runs(&mut self, uids: &[RunUid]) -> Result<u64, JobStoreError>;

    /// Deletes every finished run of a job.
    ///
    /// # Arguments
    /// * `job` - The job.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// `Residue` when data is left, else the storage failure.
    fn clear_runs(&mut self, job: &JobUid) -> Result<u64, JobStoreError>;

    /// Applies the history limits to every job.
    ///
    /// # Arguments
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn trim_runs(&mut self, now_ms: i64) -> Result<u64, JobStoreError>;

    /// Repairs run history after a crash: marks runs left running as interrupted and drops orphans.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn reconcile_runs(&mut self) -> Result<(), JobStoreError>;

    /// Reads a stored setting.
    ///
    /// # Arguments
    /// * `key` - The setting's name.
    ///
    /// # Returns
    /// Its value, or `None` when it was never set.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn meta(&self, key: &str) -> Result<Option<String>, JobStoreError>;

    /// Stores a setting.
    ///
    /// # Arguments
    /// * `key` - The setting's name.
    /// * `value` - Its value.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn set_meta(&mut self, key: &str, value: &str) -> Result<(), JobStoreError>;
}
