#![forbid(unsafe_code)]

mod calendar;
mod cron;
mod ids;
mod messages;
mod model;
mod record;
mod retention;
mod run;
mod schedule;
mod store;
mod template;

pub use cron::{CronError, CronExpr, CronField};
pub use ids::{JobUid, RunUid};
pub use model::{
    EnvVar, Field, Job, MAX_COMMAND_BYTES, MAX_CWD_BYTES, MAX_DESCRIPTION_CHARS, MAX_ENV,
    MAX_NAME_CHARS, MAX_RETRIES, MAX_STEPS, MAX_VARIABLE_NAME, Mode, Policy, Problem, Step,
    Variable, is_name, list_order,
};
pub use record::{
    JobStoreError, NewRun, RunStatus, RunSummary, SkipReason, Skipped, StepRecord, StoredRun,
    Trigger,
};
pub use retention::{Budget, MAX_RUN_AGE_MS, MAX_RUN_BYTES, MAX_RUNS_PER_JOB, expired};
pub use run::{After, Effect, Event, Outcome, Run, Signal, State, StepResult, StepState};
pub use schedule::{
    Civil, Every, FixedOffset, LocalTime, MAX_MISSED, Schedule, ScheduleError, Timing, Unit,
    civil_utc, describe, missed, next_fire, when,
};
pub use store::JobStore;
pub use template::{
    Binding, MASK, MAX_VALUE_BYTES, MIN_MASKED_CHARS, Missing, ResolveError, Resolved,
    ResolvedStep, SECRET_PREFIX, ValueProblem, mask_secrets, placeholders, render_command,
    render_value, resolve, secret_env, single_quoted_placeholders, value_problem,
};
