use std::time::Duration;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Pixels, Point, Styled, Task, Window, div, px,
};
use rustle_core::format;
use rustle_core::i18n::{Language, Text, text};
use rustle_core::ids::SessionId;
use rustle_core::metrics::{font_size, spacing};
use rustle_jobs::{Job, JobUid, RunStatus, RunSummary, RunUid, SkipReason, Trigger};
use rustle_term::{SharedTerminal, Terminal};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton};
use rustle_ui::icon::Icon;
use rustle_ui::list::{ListRow, Status, StatusDot};
use rustle_ui::overlay::{MenuEntry, ToastKind};
use rustle_ui::state::{ToHsla, UiExt};

use super::jobs::JobConfirm;
use super::runs::{LiveRun, LogView, last_result, last_status, outcome_text};
use super::{Session, Workspace};
use crate::jobs::center::{JobCenter, RunLog};
use crate::jobs::live::LogTexts;
use crate::jobs::runner::DEFAULT_SIZE;
use crate::recorder::now_ms;
use crate::terminal::{TerminalPane, format_duration, palette};

const LOG_HISTORY_LINES: usize = 10_000;

#[derive(Debug, Clone)]
pub(super) struct RunMenu {
    pub(super) summary: RunSummary,
    pub(super) name: String,
    pub(super) position: Point<Pixels>,
}

/// Names a stored run for its history row.
///
/// # Arguments
/// * `language` - The display language.
/// * `summary` - The run.
///
/// # Returns
/// Text such as `Succeeded`, `Interrupted` or `Skipped ×3`.
pub(super) fn run_title(language: Language, summary: &RunSummary) -> String {
    match &summary.status {
        RunStatus::Finished(outcome) => outcome_text(language, outcome),
        RunStatus::Running | RunStatus::Interrupted => {
            text(language, Text::Interrupted).to_string()
        }
        RunStatus::Skipped { count, .. } => format::skipped_times(language, *count),
    }
}

/// Describes when and how a stored run happened, for its history row.
///
/// # Arguments
/// * `language` - The display language.
/// * `summary` - The run.
/// * `now` - The current time in Unix milliseconds.
///
/// # Returns
/// Text such as `2 h ago · 14.9s · Manual`, or `1 h ago · Rustle was closed` for skipped runs.
pub(super) fn run_details(language: Language, summary: &RunSummary, now: i64) -> String {
    let when = format::ago(language, now, summary.started_ms);
    if let RunStatus::Skipped { reason, .. } = summary.status {
        return format!("{when} · {}", text(language, skip_reason(reason)));
    }
    let trigger = text(
        language,
        match summary.trigger {
            Trigger::Manual => Text::TriggerManual,
            Trigger::Scheduled => Text::TriggerScheduled,
        },
    );
    let took = summary
        .finished_ms
        .and_then(|finished| u64::try_from(finished - summary.started_ms).ok())
        .map(|millis| format_duration(Duration::from_millis(millis)));
    match took {
        Some(took) => format!("{when} · {took} · {trigger}"),
        None => format!("{when} · {trigger}"),
    }
}

/// Names why scheduled runs did not happen.
///
/// # Arguments
/// * `reason` - The reason.
///
/// # Returns
/// The text key.
fn skip_reason(reason: SkipReason) -> Text {
    match reason {
        SkipReason::Closed => Text::SkipClosed,
        SkipReason::Asleep => Text::SkipAsleep,
        SkipReason::Busy => Text::SkipBusy,
    }
}

/// Picks the dot of a stored run.
///
/// # Arguments
/// * `summary` - The run.
///
/// # Returns
/// The outcome's dot, amber when interrupted, grey when skipped.
pub(super) fn run_dot(summary: &RunSummary) -> Status {
    last_status(Some(summary)).unwrap_or(Status::Stopped)
}

/// Tells whether a stored run has output to show.
///
/// # Arguments
/// * `summary` - The run.
///
/// # Returns
/// False for skipped runs, which never ran.
pub(super) fn has_log(summary: &RunSummary) -> bool {
    !matches!(summary.status, RunStatus::Skipped { .. })
}

impl Workspace {
    /// Returns the stored run a session shows.
    ///
    /// # Arguments
    /// * `session` - The session.
    ///
    /// # Returns
    /// The run's log view, if the session shows a stored run.
    pub(super) fn session_log(&self, session: &Session) -> Option<&LogView> {
        let uid = session.run?;
        self.runs.logs.iter().find(|log| log.summary.uid == uid)
    }

    /// Sums up the run a session shows, live or stored.
    ///
    /// # Arguments
    /// * `session` - The session.
    /// * `language` - The display language.
    ///
    /// # Returns
    /// The state line and the dot, or `None` for a session that shows no run.
    pub(super) fn run_view(
        &self,
        session: &Session,
        language: Language,
    ) -> Option<(String, Status)> {
        if let Some(run) = self.session_run(session) {
            return Some((run.line(language), run.status()));
        }
        self.session_log(session).map(|log| {
            (
                last_result(language, Some(&log.summary), now_ms()),
                run_dot(&log.summary),
            )
        })
    }

    /// Opens a run's session: the live one, the open log, or the stored log read from disk.
    ///
    /// # Arguments
    /// * `summary` - The run.
    /// * `name` - The job's name.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn open_run(
        &mut self,
        summary: &RunSummary,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let uid = summary.uid;
        self.jobs.run_menu = None;
        if self.run_of(uid).is_some() {
            self.open_run_session(uid, true, window, cx);
            return;
        }
        if let Some(id) = self.log_session(uid) {
            self.activate(id, window, cx);
            return;
        }
        if self.runs.opening.is_some() || !has_log(summary) {
            return;
        }
        self.runs.opening = Some(uid);
        let texts = LogTexts {
            missing: cx.tr(Text::OutputMissing).to_string(),
            not_run: cx.tr(Text::StepNotRun).to_string(),
        };
        let task = JobCenter::run_log(cx, uid, texts);
        cx.spawn_in(window, async move |this, cx| {
            let log = task.await;
            this.update_in(cx, |this, window, cx| {
                this.runs.opening = None;
                match log {
                    Ok(Some(log)) => this.show_log(log, name, window, cx),
                    _ => {
                        let message = cx.tr(Text::RunLogFailed);
                        this.toasts
                            .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Finds the session that shows a stored run.
    ///
    /// # Arguments
    /// * `uid` - The run.
    ///
    /// # Returns
    /// The session, if the run's log is open.
    fn log_session(&self, uid: RunUid) -> Option<SessionId> {
        self.runs
            .logs
            .iter()
            .find(|log| log.summary.uid == uid)
            .map(|log| log.session)
            .filter(|id| self.session(*id).is_some())
    }

    /// Opens a session over a stored run's blocks and shows it.
    ///
    /// # Arguments
    /// * `log` - The run and its blocks.
    /// * `name` - The job's name.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn show_log(&mut self, log: RunLog, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let uid = log.summary.uid;
        if let Some(id) = self.log_session(uid) {
            self.activate(id, window, cx);
            return;
        }
        let mut terminal = Terminal::new(DEFAULT_SIZE, palette(cx.theme()), LOG_HISTORY_LINES);
        terminal.show_stored_blocks(log.blocks);
        let terminal = SharedTerminal::new(terminal);
        let title = name.clone();
        let id = self.add_run_session(
            uid,
            name,
            move |window, cx| TerminalPane::for_log(terminal, &title, window, cx),
            window,
            cx,
        );
        self.runs.logs.push(LogView {
            summary: log.summary,
            session: id,
        });
        self.activate(id, window, cx);
    }

    /// Opens the menu of a run's history row.
    ///
    /// # Arguments
    /// * `summary` - The run.
    /// * `name` - The job's name.
    /// * `position` - Where the menu opens, in window coordinates.
    /// * `cx` - The view's context.
    fn open_run_menu(
        &mut self,
        summary: RunSummary,
        name: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.jobs.run_menu = Some(RunMenu {
            summary,
            name,
            position,
        });
        cx.notify();
    }

    /// Lists the actions of a run's history row.
    ///
    /// # Arguments
    /// * `menu` - The run the menu belongs to.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// Open, when the run has output, and delete.
    pub(super) fn run_entries(&self, menu: &RunMenu, cx: &Context<Self>) -> Vec<MenuEntry> {
        let uid = menu.summary.uid;
        let mut entries = Vec::new();
        if has_log(&menu.summary) {
            let (summary, name) = (menu.summary.clone(), menu.name.clone());
            entries.push(MenuEntry::Action(self.menu_action(
                cx.tr(Text::OpenRun),
                Icon::Terminal,
                cx,
                move |this, window, cx| this.open_run(&summary, name.clone(), window, cx),
            )));
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::Action(self.menu_action(
            cx.tr(Text::Delete),
            Icon::Trash,
            cx,
            move |this, window, cx| this.ask_job(JobConfirm::DeleteRun(uid), window, cx),
        )));
        entries
    }

    /// Deletes a finished run and closes the session that shows it.
    ///
    /// # Arguments
    /// * `uid` - The run.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn delete_run(&mut self, uid: RunUid, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_of(uid).is_some_and(LiveRun::is_live) {
            return;
        }
        self.close_run_sessions(&[uid], window, cx);
        let task = JobCenter::delete_runs(cx, vec![uid]);
        self.await_run_delete(task, false, window, cx);
    }

    /// Deletes every finished run of a job and closes the sessions that show them.
    ///
    /// # Arguments
    /// * `job` - The job.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn clear_job_runs(
        &mut self,
        job: JobUid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let uids: Vec<RunUid> = JobCenter::runs(cx, &job)
            .iter()
            .map(|summary| summary.uid)
            .chain(
                self.runs
                    .logs
                    .iter()
                    .filter(|log| log.summary.job == job)
                    .map(|log| log.summary.uid),
            )
            .chain(self.finished_runs_of(job))
            .filter(|uid| !self.run_of(*uid).is_some_and(LiveRun::is_live))
            .collect();
        self.close_run_sessions(&uids, window, cx);
        let task = JobCenter::clear_runs(cx, job);
        self.await_run_delete(task, true, window, cx);
    }

    /// Closes the sessions that show any of the given runs, unless the run is still going.
    ///
    /// # Arguments
    /// * `uids` - The runs.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_run_sessions(&mut self, uids: &[RunUid], window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|session| session.run.is_some_and(|uid| uids.contains(&uid)))
            .filter(|session| !self.session_run(session).is_some_and(LiveRun::is_live))
            .map(|session| session.id)
            .collect();
        for id in ids {
            self.discard_session(id, window, cx);
        }
    }

    /// Shows how a run deletion ended.
    ///
    /// # Arguments
    /// * `task` - The deletion, answering the bytes freed.
    /// * `report` - True to announce the space freed.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn await_run_delete(
        &mut self,
        task: Task<Result<u64, String>>,
        report: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                let toast = match result {
                    Ok(bytes) if report => {
                        Some((ToastKind::Success, format::freed(cx.language(), bytes)))
                    }
                    Ok(_) => None,
                    Err(_) => Some((ToastKind::Error, cx.tr(Text::RunDeleteFailed).to_string())),
                };
                if let Some((kind, message)) = toast {
                    this.toasts
                        .update(cx, |toasts, cx| toasts.push(kind, message, cx));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Counts what clearing a job's history would remove.
    ///
    /// # Arguments
    /// * `job` - The job.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// How many stored runs are finished, and their size.
    pub(super) fn clearable_runs(&self, job: &JobUid, cx: &Context<Self>) -> (usize, u64) {
        JobCenter::runs(cx, job)
            .iter()
            .filter(|summary| !summary.is_live())
            .fold((0, 0), |(count, bytes), summary| {
                (count + 1, bytes + summary.bytes)
            })
    }

    /// Renders the strip above a stored run's log: its result and Run again.
    ///
    /// # Arguments
    /// * `log` - The stored run.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The strip.
    pub(super) fn render_log_header(&self, log: &LogView, cx: &Context<Self>) -> AnyElement {
        let job = log.summary.job;
        let again = JobCenter::job(cx, &job).is_some() && !self.job_busy(&job);
        let line = last_result(cx.language(), Some(&log.summary), now_ms());
        let trailing = Button::new("log-run-again", cx.tr(Text::RunAgain))
            .variant(ButtonVariant::Secondary)
            .size(ButtonSize::Small)
            .icon(Icon::Play)
            .disabled(!again)
            .on_click(cx.listener(move |this, _, window, cx| this.play_job(job, window, cx)))
            .into_any_element();
        self.run_strip(run_dot(&log.summary), line, trailing, cx)
    }

    /// Renders the runs of a job on its detail page, with the history size and Clear.
    ///
    /// # Arguments
    /// * `job` - The job.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The rows, or the "No runs yet" line.
    pub(super) fn render_job_runs(&self, job: &Job, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let language = cx.language();
        let now = now_ms();
        let stored = JobCenter::runs(cx, &job.uid);
        let live = self.job_run(&job.uid).filter(|run| run.is_live());
        let live_uid = live.map(LiveRun::uid);
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(run) = live {
            let uid = run.uid();
            rows.push(
                ListRow::new("job-run-live", run.line(language))
                    .subtitle(format::ago(language, now, run.started_ms()))
                    .trailing(
                        div()
                            .mr(px(spacing::S2))
                            .child(StatusDot::new(run.status())),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_run_session(uid, true, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        for (index, summary) in stored
            .iter()
            .filter(|summary| Some(summary.uid) != live_uid)
            .enumerate()
        {
            rows.push(self.render_run_history_row(index, summary, &job.name, now, cx));
        }
        if rows.is_empty() {
            return div()
                .flex_none()
                .px(px(spacing::S12 + spacing::S6))
                .text_size(px(font_size::SM))
                .text_color(theme.text.tertiary.hsla())
                .child(cx.tr(Text::NoRunsYet).to_string())
                .into_any_element();
        }
        let (count, bytes) = self.clearable_runs(&job.uid, cx);
        let clear = job.uid;
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(spacing::S4))
            .child(div().px(px(spacing::S6)).flex().flex_col().children(rows))
            .child(
                div()
                    .px(px(spacing::S12 + spacing::S6))
                    .flex()
                    .items_center()
                    .gap(px(spacing::S8))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(font_size::XS))
                            .text_color(theme.text.tertiary.hsla())
                            .child(format!(
                                "{} · {}",
                                cx.tr(Text::RunHistory),
                                format::size(language, bytes)
                            )),
                    )
                    .child(
                        Button::new("job-runs-clear", cx.tr(Text::ClearRuns))
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .icon(Icon::Trash)
                            .disabled(count == 0)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ask_job(JobConfirm::ClearRuns(clear), window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Renders one stored run of a job's history.
    ///
    /// # Arguments
    /// * `index` - The row's position, for its id.
    /// * `summary` - The run.
    /// * `name` - The job's name.
    /// * `now` - The current time in Unix milliseconds.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row; a click opens the run's log.
    fn render_run_history_row(
        &self,
        index: usize,
        summary: &RunSummary,
        name: &str,
        now: i64,
        cx: &Context<Self>,
    ) -> AnyElement {
        let language = cx.language();
        let (menu_summary, menu_name) = (summary.clone(), name.to_string());
        let (open_summary, open_name) = (summary.clone(), name.to_string());
        let row = ListRow::new(("job-run", index), run_title(language, summary))
            .subtitle(run_details(language, summary, now))
            .selected(
                self.active
                    .is_some_and(|id| self.log_session(summary.uid) == Some(id)),
            )
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S4))
                    .child(
                        div()
                            .mr(px(spacing::S2))
                            .child(StatusDot::new(run_dot(summary))),
                    )
                    .child(
                        IconButton::new(
                            ("job-run-more", index),
                            Icon::More,
                            cx.tr(Text::RunOptions),
                        )
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_run_menu(
                                    menu_summary.clone(),
                                    menu_name.clone(),
                                    window.mouse_position(),
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        let row = if has_log(summary) {
            row.on_click(cx.listener(move |this, _, window, cx| {
                this.open_run(&open_summary, open_name.clone(), window, cx)
            }))
        } else {
            row
        };
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustle_jobs::Outcome;

    fn summary(status: RunStatus, trigger: Trigger, finished_ms: Option<i64>) -> RunSummary {
        RunSummary {
            uid: RunUid::from_bytes([1; 16]),
            job: JobUid::from_bytes([2; 16]),
            trigger,
            status,
            started_ms: 1_000_000,
            finished_ms,
            bytes: 2048,
        }
    }

    #[test]
    fn history_rows_name_the_result_and_say_when_and_how() {
        let now = 1_000_000 + 2 * 60 * 60 * 1000;
        let done = summary(
            RunStatus::Finished(Outcome::Succeeded),
            Trigger::Manual,
            Some(1_014_900),
        );
        assert_eq!(run_title(Language::En, &done), "Succeeded");
        assert_eq!(
            run_details(Language::En, &done, now),
            "2 h ago · 14.9s · Manual"
        );
        assert_eq!(run_dot(&done), Status::Connected);
        assert!(has_log(&done));
        let failed = summary(
            RunStatus::Finished(Outcome::Failed { step: 2 }),
            Trigger::Scheduled,
            Some(1_000_042),
        );
        assert_eq!(run_title(Language::Es, &failed), "Falló en el paso 3");
        assert_eq!(
            run_details(Language::Es, &failed, now),
            "hace 2 h · 42ms · Programada"
        );
        let interrupted = summary(RunStatus::Interrupted, Trigger::Manual, None);
        assert_eq!(run_title(Language::En, &interrupted), "Interrupted");
        assert_eq!(
            run_details(Language::En, &interrupted, now),
            "2 h ago · Manual"
        );
        assert_eq!(run_dot(&interrupted), Status::Warning);
    }

    #[test]
    fn skipped_entries_count_their_fires_give_the_reason_and_have_no_log() {
        let now = 1_000_000 + 60 * 60 * 1000;
        let skipped = summary(
            RunStatus::Skipped {
                reason: SkipReason::Closed,
                count: 3,
            },
            Trigger::Scheduled,
            None,
        );
        assert_eq!(run_title(Language::En, &skipped), "Skipped ×3");
        assert_eq!(
            run_details(Language::En, &skipped, now),
            "1 h ago · Rustle was closed"
        );
        assert_eq!(run_dot(&skipped), Status::Stopped);
        assert!(!has_log(&skipped));
        let busy = summary(
            RunStatus::Skipped {
                reason: SkipReason::Busy,
                count: 1,
            },
            Trigger::Scheduled,
            None,
        );
        assert_eq!(run_title(Language::Es, &busy), "Omitida");
        assert_eq!(
            run_details(Language::Es, &busy, now),
            "hace 1 h · La ejecución anterior seguía en marcha"
        );
    }
}
