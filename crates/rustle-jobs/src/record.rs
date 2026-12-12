use std::fmt;

use crate::ids::{JobUid, RunUid};
use crate::run::{Outcome, StepResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Manual,
    Scheduled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    Closed,
    Asleep,
    Busy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Finished(Outcome),
    Interrupted,
    Skipped { reason: SkipReason, count: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    pub uid: RunUid,
    pub job: JobUid,
    pub trigger: Trigger,
    pub status: RunStatus,
    pub started_ms: i64,
    pub finished_ms: Option<i64>,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun {
    pub uid: RunUid,
    pub job: JobUid,
    pub trigger: Trigger,
    pub started_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub uid: RunUid,
    pub job: JobUid,
    pub reason: SkipReason,
    pub count: u32,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
    pub result: StepResult,
    pub command: String,
    pub started_ms: Option<i64>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRun {
    pub summary: RunSummary,
    pub steps: Vec<(StepRecord, Vec<u8>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobStoreError {
    Io(String),
    Database(String),
    Corrupt(String),
    Residue(String),
    UnknownJob,
    UnknownRun,
}

impl RunSummary {
    /// Tells whether the run's process may still be going.
    ///
    /// # Returns
    /// True while it is marked running.
    pub fn is_live(&self) -> bool {
        self.status == RunStatus::Running
    }
}

impl fmt::Display for JobStoreError {
    /// Describes the failure.
    ///
    /// # Arguments
    /// * `f` - The formatter.
    ///
    /// # Errors
    /// Propagates formatter errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobStoreError::Io(message) => write!(f, "job storage I/O failed: {message}"),
            JobStoreError::Database(message) => write!(f, "job index failed: {message}"),
            JobStoreError::Corrupt(message) => write!(f, "stored job data is damaged: {message}"),
            JobStoreError::Residue(message) => write!(f, "deletion left data behind: {message}"),
            JobStoreError::UnknownJob => write!(f, "unknown job"),
            JobStoreError::UnknownRun => write!(f, "unknown run"),
        }
    }
}

impl std::error::Error for JobStoreError {}
