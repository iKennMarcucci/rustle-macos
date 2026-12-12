#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_jobs::{
    Budget, JobUid, MAX_RUN_AGE_MS, MAX_RUN_BYTES, MAX_RUNS_PER_JOB, Outcome, RunStatus,
    RunSummary, RunUid, SkipReason, Trigger, expired,
};

const NOW: i64 = 1_800_000_000_000;

fn run(job: u8, index: u8, started_ms: i64, status: RunStatus) -> RunSummary {
    let mut bytes = [0u8; 16];
    bytes[0] = job;
    bytes[1] = index;
    RunSummary {
        uid: RunUid::from_bytes(bytes),
        job: JobUid::from_bytes([job; 16]),
        trigger: Trigger::Manual,
        status,
        started_ms,
        finished_ms: None,
        bytes: 0,
    }
}

fn done() -> RunStatus {
    RunStatus::Finished(Outcome::Succeeded)
}

#[test]
fn each_job_keeps_its_newest_runs() {
    let mut runs: Vec<RunSummary> = (0..25u8)
        .map(|index| run(1, index, NOW - i64::from(index) * 1000, done()))
        .collect();
    runs.extend((0..5u8).map(|index| run(2, index, NOW - i64::from(index), done())));
    let mut expected: Vec<RunUid> = runs[MAX_RUNS_PER_JOB..25]
        .iter()
        .map(|run| run.uid)
        .collect();
    expected.sort();
    assert_eq!(expired(&runs, NOW), expected);
}

#[test]
fn runs_older_than_thirty_days_go_and_skipped_entries_count() {
    let old = NOW - MAX_RUN_AGE_MS - 1;
    let runs = vec![
        run(1, 0, NOW, done()),
        run(1, 1, old, done()),
        run(
            1,
            2,
            old,
            RunStatus::Skipped {
                reason: SkipReason::Asleep,
                count: 3,
            },
        ),
        run(1, 3, NOW - MAX_RUN_AGE_MS, RunStatus::Interrupted),
    ];
    assert_eq!(expired(&runs, NOW), vec![runs[1].uid, runs[2].uid]);
}

#[test]
fn a_live_run_is_never_deleted() {
    let runs: Vec<RunSummary> = (0..30u8)
        .map(|index| {
            run(
                1,
                index,
                NOW - MAX_RUN_AGE_MS - i64::from(index) - 1,
                RunStatus::Running,
            )
        })
        .collect();
    assert!(expired(&runs, NOW).is_empty());
}

#[test]
fn the_budget_tracks_what_a_run_may_still_store() {
    let mut budget = Budget::default();
    assert_eq!(budget.allowance(), MAX_RUN_BYTES);
    budget.spend(MAX_RUN_BYTES - 10);
    assert_eq!(budget.allowance(), 10);
    assert!(!budget.is_spent());
    budget.spend(u64::MAX);
    assert_eq!(budget.allowance(), 0);
    assert!(budget.is_spent());
}
