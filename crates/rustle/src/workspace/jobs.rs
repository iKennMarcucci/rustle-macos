use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, Window, div, prelude::*,
    px,
};
use rustle_core::format;
use rustle_core::i18n::{Language, Text, text};
use rustle_core::metrics::{font_size, font_weight, size, spacing, terminal_font};
use rustle_jobs::{Job, JobUid, Mode, Policy, RunUid, describe};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton};
use rustle_ui::icon::{Icon, IconView};
use rustle_ui::list::{ListRow, StatusDot};
use rustle_ui::overlay::{MenuEntry, Modal, PopoverMenu, ToastKind};
use rustle_ui::state::{ToHsla, UiExt};

use super::Workspace;
use super::history::{folded_contains, section};
use super::job_form::{JobForm, Seed};
use super::run_history::RunMenu;
use super::runs::job_line;
use super::schedule::next_run_line;
use crate::jobs::center::{JobCenter, Load};
use crate::recorder::now_ms;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum JobConfirm {
    Delete(JobUid),
    Discard,
    DeleteRun(RunUid),
    ClearRuns(JobUid),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum JobChange {
    Save(Job),
    Delete(JobUid),
}

pub(super) struct JobFailure {
    change: JobChange,
    message: String,
}

pub(super) struct JobsTab {
    pub(super) form: Option<JobForm>,
    pub(super) detail: Option<JobUid>,
    pub(super) row_menu: Option<(JobUid, Point<Pixels>)>,
    pub(super) run_menu: Option<RunMenu>,
    pub(super) confirm: Option<JobConfirm>,
    pub(super) modal_focus: FocusHandle,
    pub(super) failure: Option<JobFailure>,
    pub(super) saving: bool,
}

impl JobsTab {
    /// Creates the Jobs tab state with the list showing.
    ///
    /// # Arguments
    /// * `modal_focus` - The handle confirmations focus to receive Escape.
    ///
    /// # Returns
    /// No page, menu or confirmation open.
    pub(super) fn new(modal_focus: FocusHandle) -> Self {
        Self {
            form: None,
            detail: None,
            row_menu: None,
            run_menu: None,
            confirm: None,
            modal_focus,
            failure: None,
            saving: false,
        }
    }
}

/// Finds the jobs whose name, description or a step command contains the query.
///
/// # Arguments
/// * `jobs` - The jobs in list order.
/// * `query` - The trimmed query.
///
/// # Returns
/// The matching jobs, in list order.
pub(super) fn job_matches<'a>(jobs: &'a [Job], query: &str) -> Vec<&'a Job> {
    jobs.iter()
        .filter(|job| {
            folded_contains(&job.name, query)
                || folded_contains(&job.description, query)
                || job
                    .steps
                    .iter()
                    .any(|step| folded_contains(&step.command, query))
        })
        .collect()
}

/// Sums up a job in one line: steps, where it runs and its schedule.
///
/// # Arguments
/// * `language` - The display language.
/// * `job` - The job.
///
/// # Returns
/// Text such as `3 steps · Opens a session · Not scheduled`.
pub(super) fn job_summary(language: Language, job: &Job) -> String {
    let mode = match job.mode {
        Mode::Visible => Text::SummaryVisible,
        Mode::Background => Text::SummaryBackground,
    };
    format!(
        "{} · {} · {}",
        format::steps(language, job.steps.len()),
        text(language, mode),
        describe(&job.schedule, language)
    )
}

/// Names what a step does when it fails, unless it simply stops the job.
///
/// # Arguments
/// * `language` - The display language.
/// * `policy` - The step's policy.
///
/// # Returns
/// Text such as `Continue` or `Retry · 3 times`, or `None` for Stop.
pub(super) fn policy_note(language: Language, policy: Policy) -> Option<String> {
    match policy {
        Policy::Stop => None,
        Policy::Continue => Some(text(language, Text::PolicyContinue).to_string()),
        Policy::Retry(times) => Some(format!(
            "{} · {times} {}",
            text(language, Text::PolicyRetry),
            text(language, Text::RetryTimes)
        )),
    }
}

/// Renders a failure banner with a Retry button.
///
/// # Arguments
/// * `title` - The bold line.
/// * `detail` - The cause.
/// * `busy` - True while a write is in flight, which disables Retry.
/// * `on_retry` - Called by Retry.
/// * `cx` - Application context.
///
/// # Returns
/// The banner.
fn failure_banner(
    title: SharedString,
    detail: String,
    busy: bool,
    on_retry: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .mx(px(spacing::S12))
        .mb(px(spacing::S8))
        .p(px(spacing::S8))
        .flex()
        .flex_col()
        .gap(px(spacing::S6))
        .rounded(px(spacing::S6))
        .border_1()
        .border_color(theme.status.error.hsla())
        .bg(theme.status.error.with_alpha(0.08).hsla())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(spacing::S6))
                .child(IconView::new(Icon::Error, theme.status.error.hsla()))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(font_size::SM))
                        .font_weight(FontWeight(font_weight::MEDIUM))
                        .text_color(theme.text.primary.hsla())
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(px(font_size::XS))
                .text_color(theme.text.secondary.hsla())
                .child(detail),
        )
        .child(
            div().flex().justify_end().child(
                Button::new("jobs-retry", cx.tr(Text::Retry))
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Small)
                    .disabled(busy)
                    .on_click(on_retry),
            ),
        )
        .into_any_element()
}

impl Workspace {
    /// Shows a job's detail page in place of the list.
    ///
    /// # Arguments
    /// * `uid` - The job.
    /// * `cx` - The view's context.
    fn open_job_detail(&mut self, uid: JobUid, cx: &mut Context<Self>) {
        self.jobs.detail = Some(uid);
        self.jobs.row_menu = None;
        cx.notify();
    }

    /// Goes back from the detail page to the list.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn close_job_detail(&mut self, cx: &mut Context<Self>) {
        self.jobs.detail = None;
        cx.notify();
    }

    /// Opens the menu of a job row.
    ///
    /// # Arguments
    /// * `uid` - The job.
    /// * `position` - Where the menu opens, in window coordinates.
    /// * `cx` - The view's context.
    fn open_job_menu(&mut self, uid: JobUid, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.jobs.row_menu = Some((uid, position));
        cx.notify();
    }

    /// Opens a confirmation about jobs.
    ///
    /// # Arguments
    /// * `confirm` - What would happen.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn ask_job(
        &mut self,
        confirm: JobConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jobs.confirm = Some(confirm);
        self.jobs.row_menu = None;
        self.jobs.run_menu = None;
        self.jobs.modal_focus.focus(window, cx);
        cx.notify();
    }

    /// Gives the focus back to the form, or to the terminal without one.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn refocus_after_job_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.jobs.form.as_ref() {
            Some(form) => form.name_focus(cx).focus(window, cx),
            None => self.focus_active(window, cx),
        }
    }

    /// Closes the job confirmation without doing anything.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn dismiss_job_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.jobs.confirm = None;
        self.refocus_after_job_dialog(window, cx);
        cx.notify();
    }

    /// Does what the job confirmation asked about.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn accept_job_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.jobs.confirm.take() else {
            return;
        };
        match confirm {
            JobConfirm::Delete(uid) => {
                self.delete_job(uid, window, cx);
                self.refocus_after_job_dialog(window, cx);
            }
            JobConfirm::Discard => self.close_job_form(window, cx),
            JobConfirm::DeleteRun(uid) => {
                self.delete_run(uid, window, cx);
                self.refocus_after_job_dialog(window, cx);
            }
            JobConfirm::ClearRuns(job) => {
                self.clear_job_runs(job, window, cx);
                self.refocus_after_job_dialog(window, cx);
            }
        }
        cx.notify();
    }

    /// Writes a save or a delete on the store thread, then shows the result.
    ///
    /// # Arguments
    /// * `change` - The save or delete.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn apply_job_change(
        &mut self,
        change: JobChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jobs.saving = true;
        let task = match &change {
            JobChange::Save(job) => JobCenter::save(cx, job.clone()),
            JobChange::Delete(uid) => JobCenter::delete(cx, *uid),
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.job_change_done(change, result, window, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Shows what a save or delete did.
    ///
    /// # Arguments
    /// * `change` - The save or delete.
    /// * `result` - Nothing, or the failure text.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn job_change_done(
        &mut self,
        change: JobChange,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jobs.saving = false;
        match result {
            Ok(()) => {
                self.jobs.failure = None;
                match &change {
                    JobChange::Save(_) => {
                        if self.jobs.form.is_some() {
                            self.close_job_form(window, cx);
                        }
                    }
                    JobChange::Delete(uid) => {
                        if self.jobs.detail == Some(*uid) {
                            self.jobs.detail = None;
                        }
                        if self
                            .jobs
                            .form
                            .as_ref()
                            .is_some_and(|form| form.editing() == Some(*uid))
                        {
                            self.close_job_form(window, cx);
                        }
                    }
                }
            }
            Err(message) => {
                let title = match change {
                    JobChange::Save(_) => Text::JobSaveFailed,
                    JobChange::Delete(_) => Text::JobDeleteFailed,
                };
                let toast = cx.tr(title);
                self.toasts
                    .update(cx, |toasts, cx| toasts.push(ToastKind::Error, toast, cx));
                self.jobs.failure = Some(JobFailure { change, message });
            }
        }
        cx.notify();
    }

    /// Runs the change that failed again.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn retry_job_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.saving {
            return;
        }
        if let Some(failure) = self.jobs.failure.take() {
            self.apply_job_change(failure.change, window, cx);
        }
        cx.notify();
    }

    /// Lists the actions of a job row.
    ///
    /// # Arguments
    /// * `uid` - The job.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// Run, edit, duplicate and delete.
    fn job_entries(&self, uid: JobUid, cx: &Context<Self>) -> Vec<MenuEntry> {
        let Some(job) = JobCenter::job(cx, &uid) else {
            return Vec::new();
        };
        let (edit, copy) = (job.clone(), job);
        vec![
            MenuEntry::Action(self.menu_action(
                cx.tr(Text::RunJob),
                Icon::Play,
                cx,
                move |this, window, cx| this.play_job(uid, window, cx),
            )),
            MenuEntry::Action(self.menu_action(
                cx.tr(Text::Edit),
                Icon::Pencil,
                cx,
                move |this, window, cx| this.open_job_form(Seed::Edit(edit.clone()), window, cx),
            )),
            MenuEntry::Action(self.menu_action(
                cx.tr(Text::Duplicate),
                Icon::Duplicate,
                cx,
                move |this, window, cx| {
                    this.open_job_form(Seed::Duplicate(copy.clone()), window, cx)
                },
            )),
            MenuEntry::Separator,
            MenuEntry::Action(self.menu_action(
                cx.tr(Text::Delete),
                Icon::Trash,
                cx,
                move |this, window, cx| this.ask_job(JobConfirm::Delete(uid), window, cx),
            )),
        ]
    }

    /// Renders the job menu and confirmation over the window.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The overlays that are open.
    pub(super) fn render_job_overlays(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some((uid, position)) = self.jobs.row_menu {
            let entries = self.job_entries(uid, cx);
            let entity = cx.entity().downgrade();
            overlays.push(
                PopoverMenu::new("job-row-menu", entries, move |_, cx| {
                    entity
                        .update(cx, |this, cx| {
                            this.jobs.row_menu = None;
                            cx.notify();
                        })
                        .ok();
                })
                .at(position)
                .into_any_element(),
            );
        }
        if let Some(menu) = self.jobs.run_menu.clone() {
            let entries = self.run_entries(&menu, cx);
            let entity = cx.entity().downgrade();
            overlays.push(
                PopoverMenu::new("job-run-menu", entries, move |_, cx| {
                    entity
                        .update(cx, |this, cx| {
                            this.jobs.run_menu = None;
                            cx.notify();
                        })
                        .ok();
                })
                .at(menu.position)
                .into_any_element(),
            );
        }
        if let Some(confirm) = self.jobs.confirm.clone() {
            overlays.push(self.render_job_confirm(&confirm, cx));
        }
        overlays
    }

    /// Renders a job confirmation dialog.
    ///
    /// # Arguments
    /// * `confirm` - What would happen.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The dialog.
    fn render_job_confirm(&self, confirm: &JobConfirm, cx: &mut Context<Self>) -> AnyElement {
        let language = cx.language();
        let (title, body, accept) = match confirm {
            JobConfirm::Delete(uid) if self.job_busy(uid) => (
                Text::DeleteJobTitle,
                cx.tr(Text::DeleteRunningJobBody).to_string(),
                Text::Delete,
            ),
            JobConfirm::Delete(_) => (
                Text::DeleteJobTitle,
                cx.tr(Text::DeleteJobBody).to_string(),
                Text::Delete,
            ),
            JobConfirm::Discard => (
                Text::DiscardTitle,
                cx.tr(Text::DiscardBody).to_string(),
                Text::Discard,
            ),
            JobConfirm::DeleteRun(_) => (
                Text::DeleteRunTitle,
                cx.tr(Text::DeleteRunBody).to_string(),
                Text::Delete,
            ),
            JobConfirm::ClearRuns(job) => {
                let (count, bytes) = self.clearable_runs(job, cx);
                (
                    Text::ClearRunsTitle,
                    format::clear_runs_body(language, count, bytes, self.job_busy(job)),
                    Text::Delete,
                )
            }
        };
        let entity = cx.entity().downgrade();
        Modal::new("job-confirm", cx.tr(title), body, move |window, cx| {
            entity
                .update(cx, |this, cx| this.dismiss_job_confirm(window, cx))
                .ok();
        })
        .focus(self.jobs.modal_focus.clone())
        .action(
            Button::new("job-confirm-cancel", cx.tr(Text::Cancel))
                .variant(ButtonVariant::Secondary)
                .on_click(cx.listener(|this, _, window, cx| this.dismiss_job_confirm(window, cx))),
        )
        .action(
            Button::new("job-confirm-accept", cx.tr(accept))
                .variant(ButtonVariant::Danger)
                .on_click(cx.listener(|this, _, window, cx| this.accept_job_confirm(window, cx))),
        )
        .into_any_element()
    }

    /// Renders the banner of a failed write or of jobs that could not be read.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The banner with Retry, or `None` when nothing failed.
    pub(super) fn render_jobs_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let busy = self.jobs.saving;
        if let Some(failure) = &self.jobs.failure {
            let title = match failure.change {
                JobChange::Save(_) => Text::JobSaveFailed,
                JobChange::Delete(_) => Text::JobDeleteFailed,
            };
            return Some(failure_banner(
                cx.tr(title).into(),
                failure.message.clone(),
                busy,
                cx.listener(|this, _, window, cx| this.retry_job_change(window, cx)),
                cx,
            ));
        }
        match JobCenter::load(cx) {
            Load::Failed(message) if self.jobs.form.is_none() => Some(failure_banner(
                cx.tr(Text::JobsReadFailed).into(),
                message,
                busy,
                |_, _, cx| JobCenter::reload(cx),
                cx,
            )),
            _ => None,
        }
    }

    /// Renders the page that replaces the Jobs list, if one is open.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The form or the detail page, or `None` for the list.
    pub(super) fn render_job_page(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.jobs.form.is_some() {
            return Some(self.render_job_form(cx));
        }
        let uid = self.jobs.detail?;
        match JobCenter::job(cx, &uid) {
            Some(job) => Some(self.render_job_detail(&job, cx)),
            None => {
                self.jobs.detail = None;
                None
            }
        }
    }

    /// Renders the Jobs tab below the search field.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The list, or the empty state when there are no jobs.
    pub(super) fn render_jobs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.history.query().trim().to_string();
        let jobs = JobCenter::jobs(cx);
        let banner = self.render_jobs_banner(cx);
        if jobs.is_empty() && query.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .children(banner)
                .child(self.render_empty_state(cx))
                .into_any_element();
        }
        let running = self.render_running_rows(&query, cx);
        let rows: Vec<AnyElement> = job_matches(&jobs, &query)
            .into_iter()
            .enumerate()
            .map(|(index, job)| self.render_job_row(index, job, cx))
            .collect();
        let theme = cx.theme().clone();
        let nothing = rows.is_empty() && running.is_empty();
        let sections = !running.is_empty();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(banner)
            .child(
                div()
                    .id("job-list")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S2))
                    .overflow_y_scroll()
                    .when(sections, |el| {
                        el.child(section(cx.tr(Text::Running), cx))
                            .children(running)
                            .when(!rows.is_empty(), |el| {
                                el.child(section(cx.tr(Text::TabJobs), cx))
                            })
                    })
                    .children(rows)
                    .when(nothing, |el| {
                        el.child(
                            div()
                                .px(px(spacing::S12 + spacing::S6))
                                .py(px(spacing::S12))
                                .text_size(px(font_size::SM))
                                .text_color(theme.text.tertiary.hsla())
                                .child(cx.tr(Text::NoMatches)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Renders the row of a job.
    ///
    /// # Arguments
    /// * `index` - The row's position, for element ids.
    /// * `job` - The job.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row, opening the detail page on click and the menu on a right click.
    fn render_job_row(&self, index: usize, job: &Job, cx: &Context<Self>) -> AnyElement {
        let uid = job.uid;
        let run = self.job_run(&uid);
        let stored = JobCenter::latest(cx, &uid);
        let now = now_ms();
        let (line, status) = job_line(cx.language(), run, stored.as_ref(), now);
        let live = run.filter(|run| run.is_live());
        let line = match (live, self.next_fire(&uid)) {
            (None, Some(at)) => next_run_line(cx.language(), now, at),
            _ => line,
        };
        let controls = match live {
            Some(run) => self.render_run_controls(run, "job-row-controls", cx),
            None => IconButton::new(("job-play", index), Icon::Play, cx.tr(Text::RunJob))
                .size(ButtonSize::Small)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.play_job(uid, window, cx);
                }))
                .into_any_element(),
        };
        let item = ListRow::new(("job", index), job.name.clone())
            .subtitle(line)
            .on_click(cx.listener(move |this, _, _, cx| this.open_job_detail(uid, cx)))
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S2))
                    .children(
                        status
                            .map(|status| div().mr(px(spacing::S4)).child(StatusDot::new(status))),
                    )
                    .child(controls)
                    .child(
                        IconButton::new(("job-more", index), Icon::More, cx.tr(Text::JobOptions))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_job_menu(uid, window.mouse_position(), cx);
                            })),
                    ),
            );
        div()
            .id(("job-wrap", index))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_job_menu(uid, event.position, cx)
                }),
            )
            .child(item)
            .into_any_element()
    }

    /// Renders a job's detail page: summary, steps and runs.
    ///
    /// # Arguments
    /// * `job` - The job.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The page.
    fn render_job_detail(&mut self, job: &Job, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let language = cx.language();
        let banner = self.render_jobs_banner(cx);
        let (edit, remove, play) = (job.clone(), job.uid, job.uid);
        let live = self.job_run(&job.uid).filter(|run| run.is_live());
        let runs = self.render_job_runs(job, cx);
        let open = live.map(|run| run.uid());
        let actions = match live {
            Some(run) => div()
                .flex()
                .items_center()
                .gap(px(spacing::S6))
                .child(self.render_run_controls(run, "job-detail-controls", cx))
                .when_some(open, |el, uid| {
                    el.child(
                        Button::new("job-detail-open", cx.tr(Text::OpenRun))
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_run_session(uid, true, window, cx)
                            })),
                    )
                })
                .into_any_element(),
            None => Button::new("job-detail-run", cx.tr(Text::RunJob))
                .variant(ButtonVariant::Primary)
                .size(ButtonSize::Small)
                .icon(Icon::Play)
                .on_click(cx.listener(move |this, _, window, cx| this.play_job(play, window, cx)))
                .into_any_element(),
        };
        let steps = job.steps.iter().enumerate().map(|(index, step)| {
            div()
                .flex()
                .items_start()
                .gap(px(spacing::S8))
                .child(
                    div()
                        .w(px(spacing::S16))
                        .flex_none()
                        .text_size(px(font_size::SM))
                        .text_color(theme.text.tertiary.hsla())
                        .child(format!("{}", index + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_family(terminal_font::FAMILY)
                                .text_size(px(font_size::SM))
                                .text_color(theme.text.primary.hsla())
                                .truncate()
                                .child(step.command.clone()),
                        )
                        .children(policy_note(language, step.policy).map(|note| {
                            div()
                                .text_size(px(font_size::XS))
                                .text_color(theme.text.tertiary.hsla())
                                .child(note)
                        })),
                )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S4))
                    .h(px(size::TAB_STRIP))
                    .px(px(spacing::S8))
                    .child(
                        IconButton::new("job-detail-back", Icon::ChevronLeft, cx.tr(Text::Back))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.close_job_detail(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(font_size::BASE))
                            .font_weight(FontWeight(font_weight::SEMIBOLD))
                            .text_color(theme.text.primary.hsla())
                            .child(job.name.clone()),
                    )
                    .child(
                        IconButton::new("job-detail-more", Icon::More, cx.tr(Text::JobOptions))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_job_menu(remove, window.mouse_position(), cx)
                            })),
                    ),
            )
            .children(banner)
            .child(
                div()
                    .id("job-detail")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S8))
                    .pb(px(spacing::S12))
                    .child(
                        div()
                            .flex_none()
                            .px(px(spacing::S12 + spacing::S6))
                            .flex()
                            .flex_col()
                            .gap(px(spacing::S4))
                            .when(!job.description.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_size(px(font_size::SM))
                                        .text_color(theme.text.secondary.hsla())
                                        .child(job.description.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(font_size::XS))
                                    .text_color(theme.text.tertiary.hsla())
                                    .child(job_summary(language, job)),
                            )
                            .children(self.next_fire(&job.uid).map(|at| {
                                div()
                                    .text_size(px(font_size::XS))
                                    .text_color(theme.text.secondary.hsla())
                                    .child(next_run_line(language, now_ms(), at))
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(spacing::S12 + spacing::S6))
                            .flex()
                            .items_center()
                            .gap(px(spacing::S6))
                            .child(actions)
                            .child(
                                Button::new("job-detail-edit", cx.tr(Text::Edit))
                                    .variant(ButtonVariant::Secondary)
                                    .size(ButtonSize::Small)
                                    .icon(Icon::Pencil)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_job_form(Seed::Edit(edit.clone()), window, cx)
                                    })),
                            ),
                    )
                    .child(section(cx.tr(Text::JobSteps), cx))
                    .child(
                        div()
                            .flex_none()
                            .px(px(spacing::S12 + spacing::S6))
                            .flex()
                            .flex_col()
                            .gap(px(spacing::S6))
                            .children(steps),
                    )
                    .child(section(cx.tr(Text::JobRuns), cx))
                    .child(runs),
            )
            .into_any_element()
    }
}

impl JobForm {
    /// Returns the focus handle of the name input.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The handle.
    pub(super) fn name_focus(&self, cx: &App) -> FocusHandle {
        self.name_input().focus_handle(cx)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use rustle_jobs::{Every, Schedule, Step, Unit};

    fn job(name: &str, description: &str, commands: &[&str]) -> Job {
        Job {
            uid: JobUid::from_bytes([name.len() as u8; 16]),
            name: name.to_string(),
            description: description.to_string(),
            steps: commands.iter().map(|command| Step::new(command)).collect(),
            variables: Vec::new(),
            env: Vec::new(),
            cwd: String::new(),
            mode: Mode::Visible,
            schedule: Schedule::Off,
            created_ms: 0,
            updated_ms: 0,
        }
    }

    #[test]
    fn search_looks_at_names_descriptions_and_commands_ignoring_case() {
        let jobs = vec![
            job(
                "Deploy",
                "Ship the web app",
                &["npm run build", "rsync dist host:"],
            ),
            job("Backup", "Nightly copy", &["tar czf ~/b.tgz ~/work"]),
            job("Clean", "", &["rm -rf target"]),
        ];
        let names = |query: &str| -> Vec<String> {
            job_matches(&jobs, query)
                .into_iter()
                .map(|job| job.name.clone())
                .collect()
        };
        assert_eq!(names(""), vec!["Deploy", "Backup", "Clean"]);
        assert_eq!(names("deploy"), vec!["Deploy"]);
        assert_eq!(names("NIGHTLY"), vec!["Backup"]);
        assert_eq!(names("rsync"), vec!["Deploy"]);
        assert_eq!(names("r"), vec!["Deploy", "Backup", "Clean"]);
        assert!(names("kubectl").is_empty());
    }

    #[test]
    fn rows_and_summaries_read_in_both_languages() {
        assert_eq!(
            job_line(Language::En, None, None, 0),
            ("Never run".to_string(), None)
        );
        assert_eq!(job_line(Language::Es, None, None, 0).0, "Nunca se ejecutó");
        let mut deploy = job("Deploy", "", &["make", "make install"]);
        assert_eq!(
            job_summary(Language::En, &deploy),
            "2 steps · Opens a session · Not scheduled"
        );
        deploy.mode = Mode::Background;
        deploy.steps.truncate(1);
        deploy.schedule = Schedule::Every(Every {
            amount: 15,
            unit: Unit::Minutes,
            anchor_ms: 0,
        });
        assert_eq!(
            job_summary(Language::Es, &deploy),
            "1 paso · En segundo plano · Cada 15 minutos"
        );
    }

    #[test]
    fn policies_are_named_unless_they_stop() {
        assert_eq!(policy_note(Language::En, Policy::Stop), None);
        assert_eq!(
            policy_note(Language::En, Policy::Continue).as_deref(),
            Some("Continue")
        );
        assert_eq!(
            policy_note(Language::Es, Policy::Retry(3)).as_deref(),
            Some("Reintentar · 3 veces")
        );
    }
}
