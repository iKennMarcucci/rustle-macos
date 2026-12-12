use std::collections::HashMap;
use std::time::Duration;

use rustle_jobs::{
    Job, JobUid, LocalTime, RunUid, Schedule, SkipReason, Skipped, Timing, missed, next_fire,
};

pub const SEEN_KEY: &str = "scheduler_seen";
pub const SEEN_EVERY_MS: i64 = 60_000;

const LATE_MS: i64 = 60_000;
const WAKE_MS: i64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fire {
    Start {
        job: JobUid,
        at_ms: i64,
    },
    Skip {
        job: JobUid,
        reason: SkipReason,
        count: u32,
        at_ms: i64,
    },
}

#[derive(Debug, Clone)]
struct Plan {
    schedule: Schedule,
    timing: Timing,
    next: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Scheduler {
    plans: HashMap<JobUid, Plan>,
}

/// Reads a schedule's timing when the job runs on its own.
///
/// # Arguments
/// * `job` - The job.
///
/// # Returns
/// The timing, or `None` for an unscheduled job or a schedule that does not parse.
fn timing_of(job: &Job) -> Option<Timing> {
    job.schedule.timing().ok().flatten()
}

impl Scheduler {
    /// Follows the saved jobs: new or changed schedules get their next fire after now, removed ones are dropped.
    ///
    /// # Arguments
    /// * `jobs` - Every saved job.
    /// * `now_ms` - The current time in Unix milliseconds.
    /// * `zone` - The user's time zone.
    pub fn sync(&mut self, jobs: &[Job], now_ms: i64, zone: &dyn LocalTime) {
        let mut plans = HashMap::new();
        for job in jobs {
            let Some(timing) = timing_of(job) else {
                continue;
            };
            let plan = match self.plans.remove(&job.uid) {
                Some(plan) if plan.schedule == job.schedule => plan,
                _ => Plan {
                    schedule: job.schedule.clone(),
                    next: next_fire(&timing, now_ms, zone),
                    timing,
                },
            };
            plans.insert(job.uid, plan);
        }
        self.plans = plans;
    }

    /// Decides what each job whose fire time came does: start, or skip as late or busy.
    ///
    /// # Arguments
    /// * `now_ms` - The current time in Unix milliseconds.
    /// * `zone` - The user's time zone.
    /// * `busy` - Tells whether a job has a run going.
    ///
    /// # Returns
    /// The decisions; each job's next fire moves past now.
    pub fn due(
        &mut self,
        now_ms: i64,
        zone: &dyn LocalTime,
        busy: impl Fn(&JobUid) -> bool,
    ) -> Vec<Fire> {
        let mut fires = Vec::new();
        for (job, plan) in &mut self.plans {
            let Some(at_ms) = plan.next.filter(|next| *next <= now_ms) else {
                continue;
            };
            let fire = if now_ms - at_ms > LATE_MS {
                Fire::Skip {
                    job: *job,
                    reason: SkipReason::Asleep,
                    count: missed(&plan.timing, at_ms - 1, now_ms, zone).max(1),
                    at_ms,
                }
            } else if busy(job) {
                Fire::Skip {
                    job: *job,
                    reason: SkipReason::Busy,
                    count: 1,
                    at_ms,
                }
            } else {
                Fire::Start { job: *job, at_ms }
            };
            fires.push(fire);
            plan.next = next_fire(&plan.timing, now_ms, zone);
        }
        fires.sort_by_key(|fire| match fire {
            Fire::Start { at_ms, .. } | Fire::Skip { at_ms, .. } => *at_ms,
        });
        fires
    }

    /// Returns a job's next fire.
    ///
    /// # Arguments
    /// * `job` - The job.
    ///
    /// # Returns
    /// Unix milliseconds, or `None` when it is not scheduled or never fires again.
    pub fn next(&self, job: &JobUid) -> Option<i64> {
        self.plans.get(job).and_then(|plan| plan.next)
    }

    /// Tells whether any job is scheduled.
    ///
    /// # Returns
    /// True while at least one schedule is followed.
    pub fn is_active(&self) -> bool {
        !self.plans.is_empty()
    }

    /// Says how long to sleep before looking again.
    ///
    /// # Arguments
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Returns
    /// Until the earliest fire, at most 30 s so a sleep or a clock change is noticed; `None` with nothing scheduled.
    pub fn wake_in(&self, now_ms: i64) -> Option<Duration> {
        if self.plans.is_empty() {
            return None;
        }
        let wait = self
            .plans
            .values()
            .filter_map(|plan| plan.next)
            .min()
            .map_or(WAKE_MS, |next| (next - now_ms).clamp(1, WAKE_MS));
        Some(Duration::from_millis(u64::try_from(wait).unwrap_or(1)))
    }
}

/// Lists the fires that fell while Rustle was closed, one entry per job.
///
/// # Arguments
/// * `jobs` - Every saved job.
/// * `seen_ms` - When Rustle last noted the time while a schedule existed.
/// * `now_ms` - The current time in Unix milliseconds.
/// * `zone` - The user's time zone.
///
/// # Returns
/// Skips with reason closed, dated at each job's first missed fire.
pub fn closed_gap(jobs: &[Job], seen_ms: i64, now_ms: i64, zone: &dyn LocalTime) -> Vec<Fire> {
    jobs.iter()
        .filter_map(|job| {
            let timing = timing_of(job)?;
            let from = seen_ms.max(job.updated_ms);
            let count = missed(&timing, from, now_ms, zone);
            let at_ms = next_fire(&timing, from, zone)?;
            (count > 0).then_some(Fire::Skip {
                job: job.uid,
                reason: SkipReason::Closed,
                count,
                at_ms,
            })
        })
        .collect()
}

/// Turns a skip decision into the entry the history stores.
///
/// # Arguments
/// * `fire` - The decision.
/// * `uid` - A fresh id for the entry.
///
/// # Returns
/// The entry, or `None` for a start.
pub fn skipped_entry(fire: &Fire, uid: RunUid) -> Option<Skipped> {
    match fire {
        Fire::Skip {
            job,
            reason,
            count,
            at_ms,
        } => Some(Skipped {
            uid,
            job: *job,
            reason: *reason,
            count: *count,
            at_ms: *at_ms,
        }),
        Fire::Start { .. } => None,
    }
}

/// Lists the values a scheduled run uses: each variable's default.
///
/// # Arguments
/// * `job` - The job.
///
/// # Returns
/// Name and value pairs, one per variable.
pub fn default_values(job: &Job) -> Vec<(String, String)> {
    job.variables()
        .into_iter()
        .map(|variable| {
            let value = variable.default.unwrap_or_default();
            (variable.name, value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustle_jobs::{Every, FixedOffset, Step, Unit};

    const UTC: FixedOffset = FixedOffset(0);
    const MINUTE: i64 = 60_000;
    const NOON: i64 = 1_797_076_800_000;

    fn job(byte: u8, schedule: Schedule) -> Job {
        Job {
            uid: JobUid::from_bytes([byte; 16]),
            name: format!("job {byte}"),
            description: String::new(),
            steps: vec![Step::new("echo {{target}}")],
            variables: Vec::new(),
            env: Vec::new(),
            cwd: String::new(),
            mode: rustle_jobs::Mode::Background,
            schedule,
            created_ms: NOON - 600 * MINUTE,
            updated_ms: NOON - 600 * MINUTE,
        }
    }

    fn every(minutes: u32, anchor_ms: i64) -> Schedule {
        Schedule::Every(Every {
            amount: minutes,
            unit: Unit::Minutes,
            anchor_ms,
        })
    }

    #[test]
    fn a_due_fire_starts_and_the_next_one_moves_on() {
        let jobs = [job(1, every(5, NOON)), job(2, Schedule::Off)];
        let mut scheduler = Scheduler::default();
        scheduler.sync(&jobs, NOON + MINUTE, &UTC);
        assert!(scheduler.is_active());
        assert_eq!(scheduler.next(&jobs[0].uid), Some(NOON + 5 * MINUTE));
        assert_eq!(scheduler.next(&jobs[1].uid), None);
        assert_eq!(
            scheduler.wake_in(NOON + MINUTE),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            scheduler.wake_in(NOON + 5 * MINUTE - 2000),
            Some(Duration::from_secs(2))
        );
        assert!(scheduler.due(NOON + 4 * MINUTE, &UTC, |_| false).is_empty());
        let fires = scheduler.due(NOON + 5 * MINUTE + 300, &UTC, |_| false);
        assert_eq!(
            fires,
            vec![Fire::Start {
                job: jobs[0].uid,
                at_ms: NOON + 5 * MINUTE,
            }]
        );
        assert_eq!(scheduler.next(&jobs[0].uid), Some(NOON + 10 * MINUTE));
        assert!(
            scheduler
                .due(NOON + 5 * MINUTE + 900, &UTC, |_| false)
                .is_empty()
        );
    }

    #[test]
    fn a_fire_while_the_job_runs_is_skipped_as_busy() {
        let jobs = [job(1, every(1, NOON))];
        let mut scheduler = Scheduler::default();
        scheduler.sync(&jobs, NOON, &UTC);
        let fires = scheduler.due(NOON + MINUTE + 10, &UTC, |_| true);
        assert_eq!(
            fires,
            vec![Fire::Skip {
                job: jobs[0].uid,
                reason: SkipReason::Busy,
                count: 1,
                at_ms: NOON + MINUTE,
            }]
        );
    }

    #[test]
    fn fires_missed_while_asleep_are_counted_and_never_run_late() {
        let jobs = [job(1, every(10, NOON))];
        let mut scheduler = Scheduler::default();
        scheduler.sync(&jobs, NOON, &UTC);
        let woke = NOON + 45 * MINUTE + 5000;
        let fires = scheduler.due(woke, &UTC, |_| false);
        assert_eq!(
            fires,
            vec![Fire::Skip {
                job: jobs[0].uid,
                reason: SkipReason::Asleep,
                count: 4,
                at_ms: NOON + 10 * MINUTE,
            }]
        );
        assert_eq!(scheduler.next(&jobs[0].uid), Some(NOON + 50 * MINUTE));
        let on_time = scheduler.due(NOON + 50 * MINUTE + 59_000, &UTC, |_| false);
        assert!(matches!(on_time.as_slice(), [Fire::Start { .. }]));
    }

    #[test]
    fn changing_a_schedule_recomputes_it_and_turning_it_off_drops_it() {
        let mut jobs = vec![job(1, every(10, NOON)), job(2, every(30, NOON))];
        let mut scheduler = Scheduler::default();
        scheduler.sync(&jobs, NOON, &UTC);
        jobs[0].schedule = every(15, NOON + 3 * MINUTE);
        jobs[1].name = "renamed".to_string();
        scheduler.sync(&jobs, NOON + 7 * MINUTE, &UTC);
        assert_eq!(scheduler.next(&jobs[0].uid), Some(NOON + 18 * MINUTE));
        assert_eq!(scheduler.next(&jobs[1].uid), Some(NOON + 30 * MINUTE));
        jobs[0].schedule = Schedule::Off;
        jobs[1].schedule = Schedule::Cron("not cron".to_string());
        scheduler.sync(&jobs, NOON + 8 * MINUTE, &UTC);
        assert!(!scheduler.is_active());
        assert_eq!(scheduler.wake_in(NOON), None);
    }

    #[test]
    fn cron_jobs_fire_on_their_minutes() {
        let jobs = [job(1, Schedule::Cron("*/15 * * * *".to_string()))];
        let mut scheduler = Scheduler::default();
        scheduler.sync(&jobs, NOON + 3 * MINUTE, &UTC);
        assert_eq!(scheduler.next(&jobs[0].uid), Some(NOON + 15 * MINUTE));
    }

    #[test]
    fn the_closed_gap_logs_one_entry_per_job_from_its_first_missed_fire() {
        let mut changed = job(3, every(60, NOON));
        changed.updated_ms = NOON + 150 * MINUTE;
        let jobs = [
            job(1, every(60, NOON)),
            job(2, Schedule::Off),
            changed,
            job(4, every(600, NOON)),
        ];
        let seen = NOON + 30 * MINUTE;
        let now = NOON + 245 * MINUTE;
        let fires = closed_gap(&jobs, seen, now, &UTC);
        assert_eq!(
            fires,
            vec![
                Fire::Skip {
                    job: jobs[0].uid,
                    reason: SkipReason::Closed,
                    count: 4,
                    at_ms: NOON + 60 * MINUTE,
                },
                Fire::Skip {
                    job: jobs[2].uid,
                    reason: SkipReason::Closed,
                    count: 2,
                    at_ms: NOON + 180 * MINUTE,
                },
            ]
        );
    }

    #[test]
    fn scheduled_runs_use_each_variables_default() {
        let mut scheduled = job(1, every(5, NOON));
        scheduled.variables = vec![rustle_jobs::Variable {
            name: "target".to_string(),
            default: Some("staging".to_string()),
            secret: false,
            last: Some("prod".to_string()),
        }];
        assert_eq!(
            default_values(&scheduled),
            vec![("target".to_string(), "staging".to_string())]
        );
    }
}
