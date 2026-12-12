use std::collections::HashSet;
use std::time::Duration;

use gpui::{Context, Task, Window};
use rustle_core::i18n::{Language, Text, text};
use rustle_jobs::{JobUid, LocalTime, RunUid, Trigger, when};
use rustle_macos::MacLocalTime;

use super::Workspace;
use crate::jobs::center::{JobCenter, Load};
use crate::jobs::scheduler::{Fire, SEEN_EVERY_MS, Scheduler, default_values, skipped_entry};
use crate::recorder::{now_ms, random_bytes};

#[derive(Default)]
pub(super) struct Schedules {
    scheduler: Scheduler,
    task: Option<Task<()>>,
    started: bool,
    seen_ms: i64,
}

/// Says when a coming fire is, in the user's wall-clock time.
///
/// # Arguments
/// * `language` - The display language.
/// * `now_ms` - The current time in Unix milliseconds.
/// * `at_ms` - The fire time in Unix milliseconds.
///
/// # Returns
/// Text such as `Next run: today 14:30`.
pub(super) fn next_run_line(language: Language, now_ms: i64, at_ms: i64) -> String {
    let zone = MacLocalTime;
    let moment = when(
        language,
        &zone.civil(now_ms.div_euclid(1000)),
        &zone.civil(at_ms.div_euclid(1000)),
    );
    format!("{}: {moment}", text(language, Text::NextRun))
}

impl Workspace {
    /// Follows the saved jobs' schedules; the first call after the jobs load also logs what fell while Rustle was closed.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn sync_scheduler(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if JobCenter::load(cx) != Load::Ready {
            return;
        }
        let now = now_ms();
        if !self.schedules.started {
            self.schedules.started = true;
            self.schedules.seen_ms = now;
            JobCenter::log_closed(cx, now);
        }
        let was_active = self.schedules.scheduler.is_active();
        self.schedules
            .scheduler
            .sync(&JobCenter::jobs(cx), now, &MacLocalTime);
        if !was_active && self.schedules.scheduler.is_active() {
            self.note_seen(now, cx);
        }
        self.restart_scheduler(window, cx);
    }

    /// Returns when a job runs next on its own.
    ///
    /// # Arguments
    /// * `job` - The job.
    ///
    /// # Returns
    /// Unix milliseconds, or `None` when it is not scheduled.
    pub(super) fn next_fire(&self, job: &JobUid) -> Option<i64> {
        self.schedules.scheduler.next(job)
    }

    /// Notes the time for the closed-gap log.
    ///
    /// # Arguments
    /// * `now` - The current time in Unix milliseconds.
    /// * `cx` - The view's context.
    fn note_seen(&mut self, now: i64, cx: &mut Context<Self>) {
        self.schedules.seen_ms = now;
        JobCenter::note_seen(cx, now);
    }

    /// Replaces the scheduler's timer with one that wakes at the earliest fire, or stops it with nothing scheduled.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn restart_scheduler(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.schedules.scheduler.wake_in(now_ms()) else {
            self.schedules.task = None;
            return;
        };
        self.schedules.task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut delay = first;
            loop {
                cx.background_executor().timer(delay).await;
                match this.update_in(cx, |this, window, cx| this.scheduler_tick(window, cx)) {
                    Ok(Some(next)) => delay = next,
                    _ => break,
                }
            }
        }));
    }

    /// Starts or skips the jobs whose fire time came.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// How long to sleep next, or `None` with nothing scheduled.
    fn scheduler_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Duration> {
        let now = now_ms();
        let busy: HashSet<JobUid> = JobCenter::jobs(cx)
            .iter()
            .map(|job| job.uid)
            .filter(|uid| self.job_busy(uid))
            .collect();
        let fires = self
            .schedules
            .scheduler
            .due(now, &MacLocalTime, |uid| busy.contains(uid));
        let mut skipped = Vec::new();
        for fire in &fires {
            match fire {
                Fire::Start { job, .. } => self.start_scheduled(*job, window, cx),
                Fire::Skip { .. } => {
                    let entry = random_bytes()
                        .ok()
                        .and_then(|bytes| skipped_entry(fire, RunUid::from_bytes(bytes)));
                    skipped.extend(entry);
                }
            }
        }
        if !skipped.is_empty() {
            JobCenter::skip(cx, skipped);
        }
        let active = self.schedules.scheduler.is_active();
        if active && (!fires.is_empty() || now - self.schedules.seen_ms >= SEEN_EVERY_MS) {
            self.note_seen(now, cx);
        }
        cx.notify();
        self.schedules.scheduler.wake_in(now_ms())
    }

    /// Starts a scheduled run with each variable's default.
    ///
    /// # Arguments
    /// * `uid` - The job.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn start_scheduled(&mut self, uid: JobUid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = JobCenter::job(cx, &uid) else {
            return;
        };
        let values = default_values(&job);
        self.start_run(job, values, Trigger::Scheduled, window, cx);
    }
}
