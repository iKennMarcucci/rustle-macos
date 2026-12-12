use std::collections::HashMap;

use crate::ids::RunUid;
use crate::record::RunSummary;

pub const MAX_RUNS_PER_JOB: usize = 20;
pub const MAX_RUN_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
pub const MAX_RUN_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Budget {
    used: u64,
}

/// Picks the runs to delete so each job keeps its newest 20 runs of the last 30 days.
///
/// # Arguments
/// * `runs` - Every stored run of every job.
/// * `now_ms` - The current time in Unix milliseconds.
///
/// # Returns
/// The runs to delete; a run still marked running is never picked.
pub fn expired(runs: &[RunSummary], now_ms: i64) -> Vec<RunUid> {
    let oldest_allowed = now_ms.saturating_sub(MAX_RUN_AGE_MS);
    let mut by_job: HashMap<_, Vec<&RunSummary>> = HashMap::new();
    for run in runs {
        by_job.entry(run.job).or_default().push(run);
    }
    let mut delete = Vec::new();
    for mut job_runs in by_job.into_values() {
        job_runs.sort_by_key(|run| std::cmp::Reverse((run.started_ms, run.uid)));
        for (index, run) in job_runs.into_iter().enumerate() {
            let too_many = index >= MAX_RUNS_PER_JOB;
            let too_old = run.started_ms < oldest_allowed;
            if !run.is_live() && (too_many || too_old) {
                delete.push(run.uid);
            }
        }
    }
    delete.sort();
    delete
}

impl Budget {
    /// Tells how much more output the run may store.
    ///
    /// # Returns
    /// Bytes left under the per-run limit.
    pub fn allowance(&self) -> u64 {
        MAX_RUN_BYTES.saturating_sub(self.used)
    }

    /// Counts output the run stored.
    ///
    /// # Arguments
    /// * `bytes` - The size stored.
    pub fn spend(&mut self, bytes: u64) {
        self.used = self.used.saturating_add(bytes);
    }

    /// Tells whether the run may store no more output.
    ///
    /// # Returns
    /// True once the limit is reached.
    pub fn is_spent(&self) -> bool {
        self.allowance() == 0
    }
}
