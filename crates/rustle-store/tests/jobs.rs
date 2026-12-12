#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rustle_jobs::{
    EnvVar, Every, Job, JobStore, JobStoreError, JobUid, MAX_RUN_AGE_MS, Mode, NewRun, Outcome,
    Policy, RunStatus, RunUid, Schedule, SkipReason, Skipped, Step, StepRecord, StepResult,
    StepState, Trigger, Unit, Variable,
};
use rustle_store::{RUNS_DIR, SqliteStore};

static NEXT_ROOT: AtomicUsize = AtomicUsize::new(0);
const NOW: i64 = 1_800_000_000_000;
const SECRET: &str = "QZXSECRETVALUEQZX";

struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustle-jobs-store-{}-{}",
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn job_uid(seed: u8) -> JobUid {
    JobUid::from_bytes([seed; 16])
}

fn run_uid(job: u8, index: u8) -> RunUid {
    let mut bytes = [0xa0; 16];
    bytes[0] = job;
    bytes[1] = index;
    RunUid::from_bytes(bytes)
}

fn full_job(seed: u8) -> Job {
    Job {
        uid: job_uid(seed),
        name: "Deploy ✓".to_string(),
        description: "Builds and ships".to_string(),
        steps: vec![
            Step::new("make build"),
            Step {
                command: "deploy {{target}} --token \"{{token}}\"".to_string(),
                policy: Policy::Retry(3),
            },
            Step {
                command: "notify".to_string(),
                policy: Policy::Continue,
            },
        ],
        variables: vec![
            Variable {
                name: "target".to_string(),
                default: Some("prod".to_string()),
                secret: false,
                last: Some("staging".to_string()),
            },
            Variable {
                name: "token".to_string(),
                default: Some(SECRET.to_string()),
                secret: true,
                last: Some(SECRET.to_string()),
            },
        ],
        env: vec![
            EnvVar {
                name: "RUST_LOG".to_string(),
                value: "debug".to_string(),
            },
            EnvVar {
                name: "AUTH".to_string(),
                value: "Bearer {{token}}".to_string(),
            },
        ],
        cwd: "~/code/{{target}}".to_string(),
        mode: Mode::Background,
        schedule: Schedule::Every(Every {
            amount: 15,
            unit: Unit::Minutes,
            anchor_ms: 1234,
        }),
        created_ms: 10,
        updated_ms: 20,
    }
}

fn stored(job: &Job) -> Job {
    let mut job = job.clone();
    for variable in &mut job.variables {
        if variable.secret {
            variable.default = None;
            variable.last = None;
        }
    }
    job
}

fn record(step: usize, attempt: u8, state: StepState, exit: Option<i32>) -> StepRecord {
    StepRecord {
        result: StepResult {
            step,
            attempt,
            exit,
            state,
        },
        command: format!("step {step}"),
        started_ms: exit.map(|_| NOW + 1),
        duration_ms: exit.map(|_| 42),
    }
}

fn start(store: &mut SqliteStore, job: u8, index: u8, started_ms: i64) -> RunUid {
    let uid = run_uid(job, index);
    store
        .start_run(&NewRun {
            uid,
            job: job_uid(job),
            trigger: Trigger::Manual,
            started_ms,
        })
        .unwrap();
    uid
}

fn finished_run(store: &mut SqliteStore, job: u8, index: u8, started_ms: i64) -> RunUid {
    let uid = start(store, job, index, started_ms);
    store
        .record_step(
            &uid,
            &record(0, 0, StepState::Ok, Some(0)),
            Some(&[index; 300]),
        )
        .unwrap();
    store
        .finish_run(&uid, &Outcome::Succeeded, started_ms + 5)
        .unwrap();
    uid
}

fn files_under(path: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

fn assert_absent(root: &Path, needle: &str) {
    let mut files = Vec::new();
    files_under(root, &mut files);
    for file in files {
        let bytes = fs::read(&file).unwrap_or_default();
        assert!(
            !bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes()),
            "{needle} found in {}",
            file.display()
        );
    }
}

#[test]
fn jobs_round_trip_every_field_without_secret_values() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    let mut cron = full_job(2);
    cron.schedule = Schedule::Cron("0 9 * * 1-5".to_string());
    cron.mode = Mode::Visible;
    cron.variables.clear();
    cron.env.clear();
    cron.steps.truncate(1);
    store.save(&full_job(1)).unwrap();
    store.save(&cron).unwrap();
    drop(store);
    let store = SqliteStore::open(&root.0).unwrap();
    assert_eq!(store.jobs().unwrap(), vec![stored(&full_job(1)), cron]);
    assert_absent(&root.0, SECRET);
}

#[test]
fn saving_again_replaces_the_job_and_keeps_its_runs() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    let run = finished_run(&mut store, 1, 0, NOW);
    let mut edited = full_job(1);
    edited.name = "Renamed".to_string();
    edited.steps.pop();
    edited.env.clear();
    edited.schedule = Schedule::Off;
    store.save(&edited).unwrap();
    assert_eq!(store.jobs().unwrap(), vec![stored(&edited)]);
    assert_eq!(store.runs(&edited.uid).unwrap()[0].uid, run);
}

#[test]
fn last_values_are_remembered_only_for_plain_variables() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    store
        .remember_values(
            &job_uid(1),
            &[
                ("target".to_string(), "qa".to_string()),
                ("token".to_string(), SECRET.to_string()),
                ("unknown".to_string(), "x".to_string()),
            ],
        )
        .unwrap();
    let job = store.jobs().unwrap().remove(0);
    assert_eq!(job.variables[0].last.as_deref(), Some("qa"));
    assert_eq!(job.variables[1].last, None);
    assert_absent(&root.0, SECRET);
    assert_eq!(
        store.remember_values(&job_uid(9), &[]),
        Err(JobStoreError::UnknownJob)
    );
}

#[test]
fn runs_record_steps_with_their_output_and_read_back() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    let uid = start(&mut store, 1, 0, NOW);
    assert_eq!(
        store.runs(&job_uid(1)).unwrap()[0].status,
        RunStatus::Running
    );
    let first = vec![1u8; 5000];
    let second = b"second step output".to_vec();
    let after_first = store
        .record_step(
            &uid,
            &record(0, 0, StepState::Failed, Some(1)),
            Some(&first),
        )
        .unwrap();
    assert!(after_first > 0);
    store
        .record_step(&uid, &record(0, 1, StepState::Ok, Some(0)), Some(&second))
        .unwrap();
    store
        .record_step(&uid, &record(1, 0, StepState::NotRun, None), None)
        .unwrap();
    store
        .finish_run(&uid, &Outcome::Failed { step: 1 }, NOW + 99)
        .unwrap();
    drop(store);
    let store = SqliteStore::open(&root.0).unwrap();
    let run = store.run(&uid).unwrap().unwrap();
    assert_eq!(
        run.summary.status,
        RunStatus::Finished(Outcome::Failed { step: 1 })
    );
    assert_eq!(run.summary.finished_ms, Some(NOW + 99));
    assert_eq!(run.summary.trigger, Trigger::Manual);
    assert!(run.summary.bytes >= after_first);
    assert_eq!(
        run.steps,
        vec![
            (record(0, 0, StepState::Failed, Some(1)), first),
            (record(0, 1, StepState::Ok, Some(0)), second),
            (record(1, 0, StepState::NotRun, None), Vec::new()),
        ]
    );
    let folder = store.run_dir(&uid);
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for file in fs::read_dir(&folder).unwrap().flatten() {
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(store.run(&run_uid(1, 9)).unwrap(), None);
}

#[test]
fn every_outcome_and_skip_reads_back() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    let outcomes = [
        Outcome::Succeeded,
        Outcome::CompletedWithFailures,
        Outcome::Failed { step: 2 },
        Outcome::Stopped { step: 1 },
        Outcome::CouldNotStart {
            step: 0,
            reason: "no such folder: /gone".to_string(),
        },
    ];
    for (index, outcome) in outcomes.iter().enumerate() {
        let uid = start(
            &mut store,
            1,
            u8::try_from(index).unwrap(),
            NOW + i64::try_from(index).unwrap(),
        );
        store.finish_run(&uid, outcome, NOW + 100).unwrap();
    }
    for (index, reason) in [SkipReason::Closed, SkipReason::Asleep, SkipReason::Busy]
        .into_iter()
        .enumerate()
    {
        store
            .skip_run(&Skipped {
                uid: run_uid(1, 20 + u8::try_from(index).unwrap()),
                job: job_uid(1),
                reason,
                count: 3 + u32::try_from(index).unwrap(),
                at_ms: NOW + 50 + i64::try_from(index).unwrap(),
            })
            .unwrap();
    }
    let runs = store.runs(&job_uid(1)).unwrap();
    let statuses: Vec<RunStatus> = runs.iter().map(|run| run.status.clone()).collect();
    let mut expected: Vec<RunStatus> = vec![
        RunStatus::Skipped {
            reason: SkipReason::Busy,
            count: 5,
        },
        RunStatus::Skipped {
            reason: SkipReason::Asleep,
            count: 4,
        },
        RunStatus::Skipped {
            reason: SkipReason::Closed,
            count: 3,
        },
    ];
    expected.extend(outcomes.iter().rev().cloned().map(RunStatus::Finished));
    assert_eq!(statuses, expected);
    assert_eq!(runs[0].trigger, Trigger::Scheduled);
    assert_eq!(
        store.finish_run(&run_uid(7, 7), &Outcome::Succeeded, NOW),
        Err(JobStoreError::UnknownRun)
    );
}

#[test]
fn skips_in_a_row_for_one_reason_add_up_in_one_entry() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    let skip = |store: &mut SqliteStore, seq: u8, reason: SkipReason, count: u32, at_ms: i64| {
        store
            .skip_run(&Skipped {
                uid: run_uid(1, seq),
                job: job_uid(1),
                reason,
                count,
                at_ms,
            })
            .unwrap();
    };
    let running = start(&mut store, 1, 1, NOW);
    skip(&mut store, 2, SkipReason::Busy, 1, NOW + 60_000);
    skip(&mut store, 3, SkipReason::Busy, 1, NOW + 120_000);
    store
        .finish_run(&running, &Outcome::Succeeded, NOW + 150_000)
        .unwrap();
    skip(&mut store, 4, SkipReason::Asleep, 7, NOW + 200_000);
    skip(&mut store, 5, SkipReason::Closed, 2, NOW + 300_000);
    skip(&mut store, 6, SkipReason::Closed, 999, NOW + 400_000);
    let runs = store.runs(&job_uid(1)).unwrap();
    let statuses: Vec<RunStatus> = runs.iter().map(|run| run.status.clone()).collect();
    assert_eq!(
        statuses,
        vec![
            RunStatus::Skipped {
                reason: SkipReason::Closed,
                count: 1000,
            },
            RunStatus::Skipped {
                reason: SkipReason::Asleep,
                count: 7,
            },
            RunStatus::Skipped {
                reason: SkipReason::Busy,
                count: 2,
            },
            RunStatus::Finished(Outcome::Succeeded),
        ]
    );
    assert_eq!(runs[0].started_ms, NOW + 300_000);
    assert_eq!(runs[0].finished_ms, Some(NOW + 400_000));
    assert_eq!(runs[2].started_ms, NOW + 60_000);
}

#[test]
fn deleting_a_job_leaves_zero_residue() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    store.save(&full_job(2)).unwrap();
    let marker = "QZXDELETEDJOBQZX";
    let mut doomed = full_job(3);
    doomed.name = marker.to_string();
    store.save(&doomed).unwrap();
    let runs: Vec<RunUid> = (0..3)
        .map(|index| finished_run(&mut store, 3, index, NOW))
        .collect();
    let kept = finished_run(&mut store, 1, 0, NOW);
    let freed = store.delete(&job_uid(3)).unwrap();
    assert!(freed > 0);
    for run in &runs {
        assert!(!store.run_dir(run).exists());
        assert_eq!(store.run(run).unwrap(), None);
    }
    assert!(store.run_dir(&kept).exists());
    assert_eq!(store.freelist().unwrap(), 0);
    assert_eq!(store.wal_bytes(), 0);
    assert_eq!(store.jobs().unwrap().len(), 2);
    assert_absent(&root.0, marker);
    assert_eq!(store.delete(&job_uid(3)), Err(JobStoreError::UnknownJob));
}

#[test]
fn deleting_and_clearing_runs_keeps_the_live_one() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    let first = finished_run(&mut store, 1, 0, NOW);
    let second = finished_run(&mut store, 1, 1, NOW + 1);
    let third = finished_run(&mut store, 1, 2, NOW + 2);
    let live = start(&mut store, 1, 3, NOW + 3);
    assert!(store.delete_runs(&[second, run_uid(9, 9)]).unwrap() > 0);
    let left: Vec<RunUid> = store
        .runs(&job_uid(1))
        .unwrap()
        .iter()
        .map(|run| run.uid)
        .collect();
    assert_eq!(left, vec![live, third, first]);
    store.clear_runs(&job_uid(1)).unwrap();
    let left: Vec<RunUid> = store
        .runs(&job_uid(1))
        .unwrap()
        .iter()
        .map(|run| run.uid)
        .collect();
    assert_eq!(left, vec![live]);
    assert!(!store.run_dir(&first).exists());
    assert_eq!(store.freelist().unwrap(), 0);
    assert_eq!(store.wal_bytes(), 0);
}

#[test]
fn trimming_keeps_twenty_recent_runs_per_job() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    store.save(&full_job(2)).unwrap();
    let runs: Vec<RunUid> = (0..25)
        .map(|index| finished_run(&mut store, 1, index, NOW - i64::from(index) * 1000))
        .collect();
    let old = finished_run(&mut store, 2, 0, NOW - MAX_RUN_AGE_MS - 1);
    let recent = finished_run(&mut store, 2, 1, NOW);
    let live = start(&mut store, 2, 2, NOW - MAX_RUN_AGE_MS - 5);
    assert!(store.trim_runs(NOW).unwrap() > 0);
    let left: Vec<RunUid> = store
        .runs(&job_uid(1))
        .unwrap()
        .iter()
        .map(|run| run.uid)
        .collect();
    assert_eq!(left, runs[..20].to_vec());
    let left: Vec<RunUid> = store
        .runs(&job_uid(2))
        .unwrap()
        .iter()
        .map(|run| run.uid)
        .collect();
    assert_eq!(left, vec![recent, live]);
    assert!(!store.run_dir(&old).exists());
}

#[test]
fn reconciling_interrupts_crashed_runs_and_drops_orphans() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.save(&full_job(1)).unwrap();
    let crashed = start(&mut store, 1, 0, NOW);
    store
        .record_step(
            &crashed,
            &record(0, 0, StepState::Ok, Some(0)),
            Some(b"kept"),
        )
        .unwrap();
    let damaged = finished_run(&mut store, 1, 1, NOW + 1);
    for file in fs::read_dir(store.run_dir(&damaged)).unwrap().flatten() {
        fs::remove_file(file.path()).unwrap();
    }
    let orphan = root.0.join(RUNS_DIR).join(run_uid(5, 5).to_string());
    fs::create_dir_all(&orphan).unwrap();
    fs::write(orphan.join("seg-000001.bin"), b"junk").unwrap();
    drop(store);
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.reconcile_runs().unwrap();
    let run = store.run(&crashed).unwrap().unwrap();
    assert_eq!(run.summary.status, RunStatus::Interrupted);
    assert_eq!(run.steps[0].1, b"kept".to_vec());
    let run = store.run(&damaged).unwrap().unwrap();
    assert_eq!(run.summary.status, RunStatus::Finished(Outcome::Succeeded));
    assert_eq!(run.steps[0].1, Vec::<u8>::new());
    assert_eq!(run.summary.bytes, 0);
    assert!(!orphan.exists());
}

#[test]
fn meta_values_are_stored_and_replaced() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    assert_eq!(store.meta("scheduler_seen").unwrap(), None);
    store.set_meta("scheduler_seen", "1").unwrap();
    store.set_meta("scheduler_seen", "2").unwrap();
    drop(store);
    let store = SqliteStore::open(&root.0).unwrap();
    assert_eq!(store.meta("scheduler_seen").unwrap().as_deref(), Some("2"));
}

#[test]
fn runs_need_a_known_job() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    assert_eq!(
        store.start_run(&NewRun {
            uid: run_uid(1, 1),
            job: job_uid(1),
            trigger: Trigger::Scheduled,
            started_ms: NOW,
        }),
        Err(JobStoreError::UnknownJob)
    );
    assert_eq!(
        store.record_step(&run_uid(1, 1), &record(0, 0, StepState::Ok, Some(0)), None),
        Err(JobStoreError::UnknownRun)
    );
    assert!(store.runs(&job_uid(1)).unwrap().is_empty());
}
