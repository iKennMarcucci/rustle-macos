use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, ParentElement, SharedString, Styled, Subscription, Window, actions, div,
    prelude::*, px,
};
use rustle_core::format;
use rustle_core::i18n::{Language, Text};
use rustle_core::metrics::{font_size, font_weight, size, spacing, terminal_font};
use rustle_jobs::{
    EnvVar, Every, Field, Job, JobUid, MAX_ENV, MAX_STEPS, Mode, Policy, Problem, Schedule, Step,
    Unit, Variable, next_fire,
};
use rustle_macos::MacLocalTime;
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton};
use rustle_ui::field::{Field as LabeledField, FieldMessage};
use rustle_ui::icon::Icon;
use rustle_ui::input::{InputEvent, TextInput};
use rustle_ui::layout::Card;
use rustle_ui::list::Segmented;
use rustle_ui::overlay::ToastKind;
use rustle_ui::state::{ToHsla, UiExt};
use rustle_ui::switch::Switch;

use super::Workspace;
use super::jobs::{JobChange, JobConfirm};
use super::schedule::next_run_line;
use crate::jobs::center::new_job_uid;
use crate::recorder::now_ms;

const FORM_CONTEXT: &str = "JobForm";
const DEFAULT_RETRIES: &str = "2";
const ENV_NAME_WIDTH: f32 = 112.0;
const RETRIES_WIDTH: f32 = 56.0;
const DEFAULT_EVERY: &str = "15";
const UNITS: [Unit; 3] = [Unit::Minutes, Unit::Hours, Unit::Days];
const MAX_TAB_HOPS: usize = 512;

actions!(jobs, [SaveJob, CancelJob, NextJobField, PreviousJobField]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Seed {
    New,
    Edit(Job),
    Duplicate(Job),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Name,
    Description,
    Command(u64),
    Retries,
    Default,
    Cwd,
    EnvName(u64),
    EnvValue(u64),
    Amount,
    Cron,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScheduleKind {
    Off,
    Every,
    Cron,
}

impl ScheduleKind {
    const ALL: [ScheduleKind; 3] = [ScheduleKind::Off, ScheduleKind::Every, ScheduleKind::Cron];

    /// Returns the kind of a stored schedule.
    ///
    /// # Arguments
    /// * `schedule` - The schedule.
    ///
    /// # Returns
    /// Off, Every or Cron.
    fn of(schedule: &Schedule) -> Self {
        match schedule {
            Schedule::Off => ScheduleKind::Off,
            Schedule::Every(_) => ScheduleKind::Every,
            Schedule::Cron(_) => ScheduleKind::Cron,
        }
    }

    /// Returns the kind's position in the segmented control.
    ///
    /// # Returns
    /// 0, 1 or 2.
    fn index(self) -> usize {
        Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PolicyKind {
    Stop,
    Continue,
    Retry,
}

impl PolicyKind {
    const ALL: [PolicyKind; 3] = [PolicyKind::Stop, PolicyKind::Continue, PolicyKind::Retry];

    /// Returns the kind of a stored policy.
    ///
    /// # Arguments
    /// * `policy` - The policy.
    ///
    /// # Returns
    /// Stop, Continue or Retry.
    fn of(policy: Policy) -> Self {
        match policy {
            Policy::Stop => PolicyKind::Stop,
            Policy::Continue => PolicyKind::Continue,
            Policy::Retry(_) => PolicyKind::Retry,
        }
    }

    /// Returns the kind's position in the segmented control.
    ///
    /// # Returns
    /// 0, 1 or 2.
    fn index(self) -> usize {
        Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Touched {
    pub(super) tried: bool,
    pub(super) name: bool,
    pub(super) steps: bool,
    pub(super) commands: Vec<bool>,
    pub(super) env_names: Vec<bool>,
    pub(super) schedule: bool,
}

impl Touched {
    /// Tells whether a problem shows yet: empty-field errors wait for an edit or a save attempt.
    ///
    /// # Arguments
    /// * `problem` - The problem.
    ///
    /// # Returns
    /// True when the form shows it.
    pub(super) fn shows(&self, problem: &Problem) -> bool {
        let edited = |flags: &[bool], index: usize| flags.get(index).copied().unwrap_or(false);
        self.tried
            || match problem {
                Problem::NameEmpty => self.name,
                Problem::NoSteps => self.steps,
                Problem::CommandEmpty(index) => edited(&self.commands, *index),
                Problem::EnvNameEmpty(index) => edited(&self.env_names, *index),
                Problem::Schedule(_) => self.schedule,
                _ => true,
            }
    }
}

/// Builds the policy a step card describes.
///
/// # Arguments
/// * `kind` - Stop, Continue or Retry.
/// * `retries` - The text of the retry count.
///
/// # Returns
/// The policy; a count that is not a small number becomes 0, which the job reports as out of range.
pub(super) fn card_policy(kind: PolicyKind, retries: &str) -> Policy {
    match kind {
        PolicyKind::Stop => Policy::Stop,
        PolicyKind::Continue => Policy::Continue,
        PolicyKind::Retry => Policy::Retry(retries.trim().parse().unwrap_or(0)),
    }
}

/// Prepares the job a form opens with.
///
/// # Arguments
/// * `seed` - New, edit or duplicate.
/// * `fresh` - The id a new or duplicated job takes.
/// * `language` - The display language, for the copy's name.
///
/// # Returns
/// The id being edited, if any, and the job.
pub(super) fn seed_job(seed: Seed, fresh: JobUid, language: Language) -> (Option<JobUid>, Job) {
    match seed {
        Seed::New => (
            None,
            Job {
                uid: fresh,
                name: String::new(),
                description: String::new(),
                steps: vec![Step::new("")],
                variables: Vec::new(),
                env: Vec::new(),
                cwd: String::new(),
                mode: Mode::Visible,
                schedule: Schedule::Off,
                created_ms: 0,
                updated_ms: 0,
            },
        ),
        Seed::Edit(job) => (Some(job.uid), job),
        Seed::Duplicate(mut job) => {
            job.uid = fresh;
            job.name = format::job_copy(language, &job.name);
            job.schedule = Schedule::Off;
            job.created_ms = 0;
            job.updated_ms = 0;
            for variable in &mut job.variables {
                variable.last = None;
            }
            (None, job)
        }
    }
}

/// Finds the first shown problem a part of the form owns.
///
/// # Arguments
/// * `problems` - The shown problems.
/// * `language` - The display language.
/// * `owns` - Tells whether a problem belongs to that part.
///
/// # Returns
/// The error line, or `None`.
pub(super) fn first_message(
    problems: &[Problem],
    language: Language,
    owns: impl Fn(&Problem) -> bool,
) -> Option<FieldMessage> {
    problems
        .iter()
        .find(|problem| owns(problem))
        .map(|problem| FieldMessage::Error(problem.message(language).into()))
}

/// Tells whether a problem belongs to a step's retry count rather than its command.
///
/// # Arguments
/// * `problem` - The problem.
/// * `index` - The step.
///
/// # Returns
/// True for that step's out-of-range count.
fn retries_problem(problem: &Problem, index: usize) -> bool {
    *problem == Problem::RetriesOutOfRange(index)
}

/// Tells whether a problem belongs under a step's command.
///
/// # Arguments
/// * `problem` - The problem.
/// * `index` - The step.
///
/// # Returns
/// True for that step's problems other than the retry count.
fn command_problem(problem: &Problem, index: usize) -> bool {
    problem.field() == Field::Step(index) && !retries_problem(problem, index)
}

struct StepCard {
    key: u64,
    command: Entity<TextInput>,
    retries: Entity<TextInput>,
    policy: PolicyKind,
    edited: bool,
    _subscriptions: Vec<Subscription>,
}

struct VariableRow {
    name: String,
    default: Entity<TextInput>,
    secret: bool,
    last: Option<String>,
    _subscription: Subscription,
}

struct EnvRow {
    key: u64,
    name: Entity<TextInput>,
    value: Entity<TextInput>,
    edited: bool,
    _subscriptions: Vec<Subscription>,
}

pub(super) struct JobForm {
    focus: FocusHandle,
    editing: Option<JobUid>,
    base: Job,
    initial: Job,
    name: Entity<TextInput>,
    description: Entity<TextInput>,
    steps: Vec<StepCard>,
    variables: Vec<VariableRow>,
    parked: Vec<VariableRow>,
    cwd: Entity<TextInput>,
    env: Vec<EnvRow>,
    mode: Mode,
    schedule_kind: ScheduleKind,
    amount: Entity<TextInput>,
    unit: Unit,
    cron: Entity<TextInput>,
    schedule_edited: bool,
    opened_ms: i64,
    name_edited: bool,
    steps_edited: bool,
    tried: bool,
    next_key: u64,
    _subscriptions: Vec<Subscription>,
}

impl JobForm {
    /// Returns the job being edited.
    ///
    /// # Returns
    /// Its id, or `None` for a new or duplicated job.
    pub(super) fn editing(&self) -> Option<JobUid> {
        self.editing
    }

    /// Returns the name input.
    ///
    /// # Returns
    /// The input.
    pub(super) fn name_input(&self) -> &Entity<TextInput> {
        &self.name
    }

    /// Hands out a key that identifies a new card or row.
    ///
    /// # Returns
    /// A key no other card or row of the form uses.
    fn take_key(&mut self) -> u64 {
        self.next_key += 1;
        self.next_key
    }

    /// Builds the job the form describes.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The job, with the name, description, folder and variable names trimmed.
    fn draft(&self, cx: &App) -> Job {
        let read = |input: &Entity<TextInput>| input.read(cx).text().to_string();
        let mut job = self.base.clone();
        job.name = read(&self.name).trim().to_string();
        job.description = read(&self.description).trim().to_string();
        job.steps = self
            .steps
            .iter()
            .map(|card| Step {
                command: read(&card.command),
                policy: card_policy(card.policy, &read(&card.retries)),
            })
            .collect();
        job.variables = self
            .variables
            .iter()
            .map(|row| {
                let default = read(&row.default);
                Variable {
                    name: row.name.clone(),
                    default: (!row.secret && !default.is_empty()).then_some(default),
                    secret: row.secret,
                    last: if row.secret { None } else { row.last.clone() },
                }
            })
            .collect();
        job.env = self
            .env
            .iter()
            .map(|row| EnvVar {
                name: read(&row.name).trim().to_string(),
                value: read(&row.value),
            })
            .collect();
        job.cwd = read(&self.cwd).trim().to_string();
        job.mode = self.mode;
        job.schedule = self.schedule_at(cx, self.opened_ms);
        job.normalize_variables();
        job
    }

    /// Builds the schedule the form describes.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `anchor_ms` - Where a new or changed interval starts counting.
    ///
    /// # Returns
    /// The schedule; an interval the job already had keeps its anchor.
    fn schedule_at(&self, cx: &App, anchor_ms: i64) -> Schedule {
        match self.schedule_kind {
            ScheduleKind::Off => Schedule::Off,
            ScheduleKind::Cron => Schedule::Cron(self.cron.read(cx).text().trim().to_string()),
            ScheduleKind::Every => {
                let amount = self.amount.read(cx).text().trim().parse().unwrap_or(0);
                let anchor_ms = match &self.base.schedule {
                    Schedule::Every(kept) if kept.amount == amount && kept.unit == self.unit => {
                        kept.anchor_ms
                    }
                    _ => anchor_ms,
                };
                Schedule::Every(Every {
                    amount,
                    unit: self.unit,
                    anchor_ms,
                })
            }
        }
    }

    /// Says when the schedule the form describes would run next if saved now.
    ///
    /// # Arguments
    /// * `language` - The display language.
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// Text such as `Next run: today 14:30`, or `None` when unscheduled or not valid yet.
    fn next_run(&self, language: Language, cx: &App) -> Option<String> {
        let now = now_ms();
        let timing = self.schedule_at(cx, now).timing().ok().flatten()?;
        let at = next_fire(&timing, now, &MacLocalTime)?;
        Some(next_run_line(language, now, at))
    }

    /// Tells whether the form differs from what it opened with.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// True when closing it would lose typing.
    fn dirty(&self, cx: &App) -> bool {
        self.draft(cx) != self.initial
    }

    /// Collects which parts were edited, to decide which empty-field errors show.
    ///
    /// # Returns
    /// The flags.
    fn touched(&self) -> Touched {
        Touched {
            tried: self.tried,
            name: self.name_edited,
            steps: self.steps_edited,
            commands: self.steps.iter().map(|card| card.edited).collect(),
            env_names: self.env.iter().map(|row| row.edited).collect(),
            schedule: self.schedule_edited,
        }
    }
}

/// Binds ⌘↩, Escape and Tab inside the job form.
///
/// # Arguments
/// * `cx` - Application context.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-enter", SaveJob, Some(FORM_CONTEXT)),
        KeyBinding::new("escape", CancelJob, Some(FORM_CONTEXT)),
        KeyBinding::new("tab", NextJobField, Some(FORM_CONTEXT)),
        KeyBinding::new("shift-tab", PreviousJobField, Some(FORM_CONTEXT)),
    ]);
}

/// Creates a form input that reports its changes to the workspace.
///
/// # Arguments
/// * `placeholder` - The hint shown while empty.
/// * `value` - The starting text.
/// * `mono` - True for commands, names and paths.
/// * `source` - What the input edits.
/// * `cx` - The view's context.
///
/// # Returns
/// The input and its subscription.
fn job_input(
    placeholder: SharedString,
    value: &str,
    mono: bool,
    source: Source,
    cx: &mut Context<Workspace>,
) -> (Entity<TextInput>, Subscription) {
    let input = cx.new(|cx| {
        let input = TextInput::new(placeholder, cx);
        let mut input = if mono { input.mono() } else { input };
        input.set_text(value, cx);
        input
    });
    let subscription = cx.subscribe(
        &input,
        move |this: &mut Workspace, _, _: &InputEvent, cx| this.job_input_changed(source, cx),
    );
    (input, subscription)
}

/// Creates the card of a step.
///
/// # Arguments
/// * `key` - The card's key.
/// * `step` - The step it starts with.
/// * `cx` - The view's context.
///
/// # Returns
/// The card.
fn step_card(key: u64, step: &Step, cx: &mut Context<Workspace>) -> StepCard {
    let placeholder = cx.tr(Text::StepPlaceholder).into();
    let (command, on_command) =
        job_input(placeholder, &step.command, true, Source::Command(key), cx);
    let count = match step.policy {
        Policy::Retry(times) => times.to_string(),
        Policy::Stop | Policy::Continue => DEFAULT_RETRIES.to_string(),
    };
    let (retries, on_retries) = job_input("".into(), &count, true, Source::Retries, cx);
    StepCard {
        key,
        command,
        retries,
        policy: PolicyKind::of(step.policy),
        edited: false,
        _subscriptions: vec![on_command, on_retries],
    }
}

/// Creates the row of a variable.
///
/// # Arguments
/// * `variable` - Its settings.
/// * `cx` - The view's context.
///
/// # Returns
/// The row.
fn variable_row(variable: &Variable, cx: &mut Context<Workspace>) -> VariableRow {
    let (default, subscription) = job_input(
        "".into(),
        variable.default.as_deref().unwrap_or_default(),
        true,
        Source::Default,
        cx,
    );
    VariableRow {
        name: variable.name.clone(),
        default,
        secret: variable.secret,
        last: variable.last.clone(),
        _subscription: subscription,
    }
}

/// Creates the row of an environment variable.
///
/// # Arguments
/// * `key` - The row's key.
/// * `env` - The variable it starts with.
/// * `cx` - The view's context.
///
/// # Returns
/// The row.
fn env_row(key: u64, env: &EnvVar, cx: &mut Context<Workspace>) -> EnvRow {
    let (name_hint, value_hint) = (
        cx.tr(Text::EnvNamePlaceholder).into(),
        cx.tr(Text::EnvValuePlaceholder).into(),
    );
    let (name, on_name) = job_input(name_hint, &env.name, true, Source::EnvName(key), cx);
    let (value, on_value) = job_input(value_hint, &env.value, true, Source::EnvValue(key), cx);
    EnvRow {
        key,
        name,
        value,
        edited: false,
        _subscriptions: vec![on_name, on_value],
    }
}

/// Renders a section title in the style of a field label.
///
/// # Arguments
/// * `label` - The title.
/// * `cx` - Application context.
///
/// # Returns
/// The title.
fn form_label(label: &str, cx: &App) -> AnyElement {
    div()
        .text_size(px(font_size::SM))
        .text_color(cx.theme().text.secondary.hsla())
        .child(label.to_string())
        .into_any_element()
}

/// Renders a line of small text in a color.
///
/// # Arguments
/// * `message` - The error or hint, if any.
/// * `cx` - Application context.
///
/// # Returns
/// The line, or `None` without a message.
fn message_line(message: Option<FieldMessage>, cx: &App) -> Option<AnyElement> {
    let theme = cx.theme();
    let (text, color) = match message? {
        FieldMessage::Error(text) => (text, theme.status.error),
        FieldMessage::Hint(text) => (text, theme.text.tertiary),
    };
    Some(
        div()
            .text_size(px(font_size::SM))
            .text_color(color.hsla())
            .child(text)
            .into_any_element(),
    )
}

impl Workspace {
    /// Opens the job form in place of the list or the detail page.
    ///
    /// # Arguments
    /// * `seed` - New, edit or duplicate.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn open_job_form(
        &mut self,
        seed: Seed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fresh = match &seed {
            Seed::Edit(job) => Some(job.uid),
            Seed::New | Seed::Duplicate(_) => new_job_uid(),
        };
        let Some(fresh) = fresh else {
            let message = cx.tr(Text::JobSaveFailed);
            self.toasts
                .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
            return;
        };
        let (editing, base) = seed_job(seed, fresh, cx.language());
        let (name_hint, description_hint, cwd_hint) = (
            cx.tr(Text::JobNamePlaceholder).into(),
            cx.tr(Text::DescriptionPlaceholder).into(),
            cx.tr(Text::JobFolderPlaceholder).into(),
        );
        let (name, on_name) = job_input(name_hint, &base.name, false, Source::Name, cx);
        let (description, on_description) = job_input(
            description_hint,
            &base.description,
            false,
            Source::Description,
            cx,
        );
        let (cwd, on_cwd) = job_input(cwd_hint, &base.cwd, true, Source::Cwd, cx);
        let (every, unit, expression) = match &base.schedule {
            Schedule::Every(every) => (every.amount.to_string(), every.unit, String::new()),
            Schedule::Cron(text) => (DEFAULT_EVERY.to_string(), Unit::Minutes, text.clone()),
            Schedule::Off => (DEFAULT_EVERY.to_string(), Unit::Minutes, String::new()),
        };
        let (amount, on_amount) =
            job_input(DEFAULT_EVERY.into(), &every, false, Source::Amount, cx);
        let (cron, on_cron) = job_input(
            cx.tr(Text::CronPlaceholder).into(),
            &expression,
            true,
            Source::Cron,
            cx,
        );
        let mut next_key = 0;
        let steps = base
            .steps
            .iter()
            .map(|step| {
                next_key += 1;
                step_card(next_key, step, cx)
            })
            .collect();
        let env = base
            .env
            .iter()
            .map(|env| {
                next_key += 1;
                env_row(next_key, env, cx)
            })
            .collect();
        let variables = base
            .variables()
            .iter()
            .map(|variable| variable_row(variable, cx))
            .collect();
        name.focus_handle(cx).focus(window, cx);
        let mut form = JobForm {
            focus: cx.focus_handle(),
            editing,
            initial: base.clone(),
            mode: base.mode,
            schedule_kind: ScheduleKind::of(&base.schedule),
            amount,
            unit,
            cron,
            schedule_edited: false,
            opened_ms: now_ms(),
            base,
            name,
            description,
            steps,
            variables,
            parked: Vec::new(),
            cwd,
            env,
            name_edited: false,
            steps_edited: false,
            tried: false,
            next_key,
            _subscriptions: vec![on_name, on_description, on_cwd, on_amount, on_cron],
        };
        form.initial = form.draft(cx);
        self.jobs.form = Some(form);
        self.jobs.failure = None;
        self.jobs.row_menu = None;
        self.refresh_job_invalid(cx);
        cx.notify();
    }

    /// Records what changed and updates the variables and the error states.
    ///
    /// # Arguments
    /// * `source` - The input the user typed in.
    /// * `cx` - The view's context.
    fn job_input_changed(&mut self, source: Source, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        match source {
            Source::Name => form.name_edited = true,
            Source::Command(key) => {
                if let Some(card) = form.steps.iter_mut().find(|card| card.key == key) {
                    card.edited = true;
                }
            }
            Source::EnvName(key) | Source::EnvValue(key) => {
                if let Some(row) = form.env.iter_mut().find(|row| row.key == key) {
                    row.edited = true;
                }
            }
            Source::Amount | Source::Cron => form.schedule_edited = true,
            Source::Description | Source::Retries | Source::Default | Source::Cwd => {}
        }
        if matches!(
            source,
            Source::Command(_) | Source::EnvValue(_) | Source::Cwd
        ) {
            self.sync_job_variables(cx);
        }
        self.refresh_job_invalid(cx);
        cx.notify();
    }

    /// Matches the variable rows to the placeholders the steps, environment and folder use now.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn sync_job_variables(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        let names = form.draft(cx).variable_names();
        let unchanged = names.len() == form.variables.len()
            && names
                .iter()
                .zip(&form.variables)
                .all(|(name, row)| *name == row.name);
        if unchanged {
            return;
        }
        let mut pool = std::mem::take(&mut form.variables);
        pool.append(&mut form.parked);
        let mut rows = Vec::new();
        for name in &names {
            match pool.iter().position(|row| row.name == *name) {
                Some(at) => rows.push(pool.remove(at)),
                None => rows.push(variable_row(&Variable::named(name), cx)),
            }
        }
        pool.retain(|row| row.secret || !row.default.read(cx).text().is_empty());
        form.variables = rows;
        form.parked = pool;
    }

    /// Draws each input of the form in the error color while its error shows.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn refresh_job_invalid(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_ref() else {
            return;
        };
        let touched = form.touched();
        let shown: Vec<Problem> = form
            .draft(cx)
            .problems()
            .into_iter()
            .filter(|problem| touched.shows(problem))
            .collect();
        let owns = |field: Field| shown.iter().any(|problem| problem.field() == field);
        let schedule = shown
            .iter()
            .any(|problem| matches!(problem, Problem::Schedule(_)));
        let mut marks = vec![
            (form.name.clone(), owns(Field::Name)),
            (form.description.clone(), owns(Field::Description)),
            (form.cwd.clone(), owns(Field::Cwd)),
            (form.amount.clone(), schedule),
            (form.cron.clone(), schedule),
        ];
        for (index, card) in form.steps.iter().enumerate() {
            let command = shown.iter().any(|problem| command_problem(problem, index));
            let retries = shown.iter().any(|problem| retries_problem(problem, index));
            marks.push((card.command.clone(), command));
            marks.push((card.retries.clone(), retries));
        }
        for (index, row) in form.variables.iter().enumerate() {
            marks.push((row.default.clone(), owns(Field::Variable(index))));
        }
        for (index, row) in form.env.iter().enumerate() {
            marks.push((row.name.clone(), owns(Field::EnvName(index))));
            marks.push((row.value.clone(), owns(Field::EnvValue(index))));
        }
        for (input, invalid) in marks {
            input.update(cx, |input, cx| input.set_invalid(invalid, cx));
        }
    }

    /// Saves the form when nothing is wrong with it.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn save_job_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        form.tried = true;
        self.refresh_job_invalid(cx);
        cx.notify();
        let Some(form) = self.jobs.form.as_ref() else {
            return;
        };
        let now = now_ms();
        let mut job = form.draft(cx);
        job.schedule = form.schedule_at(cx, now);
        if !job.problems().is_empty() || self.jobs.saving {
            return;
        }
        if form.editing.is_none() {
            job.created_ms = now;
        }
        job.updated_ms = now;
        self.apply_job_change(JobChange::Save(job), window, cx);
    }

    /// Closes the form, asking first when it holds changes.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn cancel_job_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = self.jobs.form.as_ref().is_some_and(|form| form.dirty(cx));
        if dirty {
            self.ask_job(JobConfirm::Discard, window, cx);
        } else {
            self.close_job_form(window, cx);
        }
    }

    /// Closes the form and gives the terminal its focus back.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn close_job_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.jobs.form = None;
        self.jobs.failure = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Moves the focus to the next or previous control of the form, skipping the rest of the window.
    ///
    /// # Arguments
    /// * `forward` - True for the next control.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn move_job_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.jobs.form.as_ref().map(|form| form.focus.clone()) else {
            return;
        };
        for _ in 0..MAX_TAB_HOPS {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            if scope.contains_focused(window, cx) {
                return;
            }
        }
    }

    /// Updates the form after cards or rows were added, moved or removed.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn job_form_reshaped(&mut self, cx: &mut Context<Self>) {
        self.sync_job_variables(cx);
        self.refresh_job_invalid(cx);
        cx.notify();
    }

    /// Adds an empty step at the end and focuses its command.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn add_job_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        if form.steps.len() >= MAX_STEPS {
            return;
        }
        let key = form.take_key();
        let card = step_card(key, &Step::new(""), cx);
        card.command.focus_handle(cx).focus(window, cx);
        form.steps.push(card);
        self.job_form_reshaped(cx);
    }

    /// Moves a step one place up or down.
    ///
    /// # Arguments
    /// * `key` - The step's card.
    /// * `up` - True to move it up.
    /// * `cx` - The view's context.
    fn move_job_step(&mut self, key: u64, up: bool, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        let Some(at) = form.steps.iter().position(|card| card.key == key) else {
            return;
        };
        let other = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(other) = other.filter(|other| *other < form.steps.len()) {
            form.steps.swap(at, other);
        }
        self.job_form_reshaped(cx);
    }

    /// Removes a step.
    ///
    /// # Arguments
    /// * `key` - The step's card.
    /// * `cx` - The view's context.
    fn remove_job_step(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        form.steps.retain(|card| card.key != key);
        form.steps_edited = true;
        self.job_form_reshaped(cx);
    }

    /// Chooses what a step does when it fails.
    ///
    /// # Arguments
    /// * `key` - The step's card.
    /// * `index` - The chosen option: Stop, Continue or Retry.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn set_step_policy(
        &mut self,
        key: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        let Some(card) = form.steps.iter_mut().find(|card| card.key == key) else {
            return;
        };
        card.policy = PolicyKind::ALL
            .get(index)
            .copied()
            .unwrap_or(PolicyKind::Stop);
        if card.policy == PolicyKind::Retry {
            let retries = card.retries.clone();
            retries.update(cx, |input, cx| {
                let count = if input.text().trim().is_empty() {
                    DEFAULT_RETRIES.to_string()
                } else {
                    input.text().to_string()
                };
                input.set_text_selected(&count, cx);
            });
            retries.focus_handle(cx).focus(window, cx);
        }
        self.refresh_job_invalid(cx);
        cx.notify();
    }

    /// Marks a variable as secret or not.
    ///
    /// # Arguments
    /// * `name` - The variable.
    /// * `secret` - True to ask for it every time and never save it.
    /// * `cx` - The view's context.
    fn set_variable_secret(&mut self, name: &str, secret: bool, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        if let Some(row) = form.variables.iter_mut().find(|row| row.name == name) {
            row.secret = secret;
        }
        self.refresh_job_invalid(cx);
        cx.notify();
    }

    /// Adds an empty environment row and focuses its name.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn add_job_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        if form.env.len() >= MAX_ENV {
            return;
        }
        let key = form.take_key();
        let empty = EnvVar {
            name: String::new(),
            value: String::new(),
        };
        let row = env_row(key, &empty, cx);
        row.name.focus_handle(cx).focus(window, cx);
        form.env.push(row);
        self.job_form_reshaped(cx);
    }

    /// Removes an environment row.
    ///
    /// # Arguments
    /// * `key` - The row.
    /// * `cx` - The view's context.
    fn remove_job_env(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        form.env.retain(|row| row.key != key);
        self.job_form_reshaped(cx);
    }

    /// Chooses where the job runs.
    ///
    /// # Arguments
    /// * `index` - 0 for a session, 1 for the background.
    /// * `cx` - The view's context.
    fn set_job_mode(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(form) = self.jobs.form.as_mut() {
            form.mode = if index == 0 {
                Mode::Visible
            } else {
                Mode::Background
            };
            cx.notify();
        }
    }

    /// Picks whether and how the job runs on its own, focusing the field the choice needs.
    ///
    /// # Arguments
    /// * `index` - 0 for off, 1 for an interval, 2 for a cron expression.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn set_schedule_kind(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.jobs.form.as_mut() else {
            return;
        };
        form.schedule_kind = ScheduleKind::ALL
            .get(index)
            .copied()
            .unwrap_or(ScheduleKind::Off);
        let field = match form.schedule_kind {
            ScheduleKind::Every => Some(form.amount.clone()),
            ScheduleKind::Cron => Some(form.cron.clone()),
            ScheduleKind::Off => None,
        };
        if let Some(field) = field {
            field.focus_handle(cx).focus(window, cx);
        }
        self.refresh_job_invalid(cx);
        cx.notify();
    }

    /// Picks the unit of the interval.
    ///
    /// # Arguments
    /// * `index` - 0 for minutes, 1 for hours, 2 for days.
    /// * `cx` - The view's context.
    fn set_schedule_unit(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(form) = self.jobs.form.as_mut() {
            form.unit = UNITS.get(index).copied().unwrap_or(Unit::Minutes);
            self.refresh_job_invalid(cx);
            cx.notify();
        }
    }

    /// Renders the card of one step.
    ///
    /// # Arguments
    /// * `index` - The step's position.
    /// * `count` - How many steps there are.
    /// * `card` - The card.
    /// * `shown` - The problems the form shows.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The card.
    fn render_step_card(
        &self,
        index: usize,
        count: usize,
        card: &StepCard,
        shown: &[Problem],
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let language = cx.language();
        let key = card.key;
        let id = key as usize;
        let entity = cx.entity().downgrade();
        let options = [Text::PolicyStop, Text::PolicyContinue, Text::PolicyRetry]
            .into_iter()
            .map(|option| SharedString::from(cx.tr(option)))
            .collect();
        Card::new()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S2))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(font_size::SM))
                            .font_weight(FontWeight(font_weight::SEMIBOLD))
                            .text_color(theme.text.secondary.hsla())
                            .child(format::step_title(language, index + 1)),
                    )
                    .child(
                        IconButton::new(("job-step-up", id), Icon::ArrowUp, cx.tr(Text::MoveUp))
                            .size(ButtonSize::Small)
                            .disabled(index == 0)
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.move_job_step(key, true, cx)
                                }),
                            ),
                    )
                    .child(
                        IconButton::new(
                            ("job-step-down", id),
                            Icon::ArrowDown,
                            cx.tr(Text::MoveDown),
                        )
                        .size(ButtonSize::Small)
                        .disabled(index + 1 == count)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.move_job_step(key, false, cx)),
                        ),
                    )
                    .child(
                        IconButton::new(
                            ("job-step-remove", id),
                            Icon::Trash,
                            cx.tr(Text::RemoveStep),
                        )
                        .size(ButtonSize::Small)
                        .disabled(count == 1)
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_job_step(key, cx))),
                    ),
            )
            .child(
                LabeledField::new(cx.tr(Text::Command), card.command.clone()).message(
                    first_message(shown, language, |problem| command_problem(problem, index)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S4))
                    .child(form_label(cx.tr(Text::IfItFails), cx))
                    .child(
                        Segmented::new(("job-step-policy", id), options, card.policy.index())
                            .on_select(move |index, window, cx| {
                                entity
                                    .update(cx, |this, cx| {
                                        this.set_step_policy(key, *index, window, cx)
                                    })
                                    .ok();
                            }),
                    )
                    .when(card.policy == PolicyKind::Retry, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(spacing::S6))
                                .child(div().w(px(RETRIES_WIDTH)).child(card.retries.clone()))
                                .child(
                                    div()
                                        .text_size(px(font_size::SM))
                                        .text_color(theme.text.secondary.hsla())
                                        .child(cx.tr(Text::RetryTimes)),
                                ),
                        )
                    })
                    .children(message_line(
                        first_message(shown, language, |problem| retries_problem(problem, index)),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// Renders the row of one variable.
    ///
    /// # Arguments
    /// * `index` - The variable's position.
    /// * `row` - The row.
    /// * `shown` - The problems the form shows.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row.
    fn render_variable_row(
        &self,
        index: usize,
        row: &VariableRow,
        shown: &[Problem],
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let language = cx.language();
        let entity = cx.entity().downgrade();
        let name = row.name.clone();
        let message = first_message(shown, language, |problem| {
            problem.field() == Field::Variable(index)
        });
        Card::new()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S8))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(terminal_font::FAMILY)
                            .text_size(px(font_size::SM))
                            .text_color(theme.text.primary.hsla())
                            .child(format!("{{{{{}}}}}", row.name)),
                    )
                    .child(
                        Switch::new(("job-variable-secret", index), row.secret)
                            .label(cx.tr(Text::SecretVariable))
                            .on_toggle(move |secret, _, cx| {
                                entity
                                    .update(cx, |this, cx| {
                                        this.set_variable_secret(&name, *secret, cx)
                                    })
                                    .ok();
                            }),
                    ),
            )
            .when(!row.secret, |el| {
                el.child(
                    LabeledField::new(cx.tr(Text::DefaultValue), row.default.clone())
                        .message(message.clone()),
                )
            })
            .when(row.secret, |el| {
                el.children(message_line(
                    Some(FieldMessage::Hint(cx.tr(Text::SecretHint).into())),
                    cx,
                ))
                .children(message_line(message.clone(), cx))
            })
            .into_any_element()
    }

    /// Renders one environment row.
    ///
    /// # Arguments
    /// * `index` - The row's position.
    /// * `row` - The row.
    /// * `shown` - The problems the form shows.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The name and value inputs with a remove button, and the row's error.
    fn render_env_row(
        &self,
        index: usize,
        row: &EnvRow,
        shown: &[Problem],
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = row.key;
        let message = first_message(
            shown,
            cx.language(),
            |problem| matches!(problem.field(), Field::EnvName(at) | Field::EnvValue(at) if at == index),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(spacing::S4))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S6))
                    .child(
                        div()
                            .w(px(ENV_NAME_WIDTH))
                            .flex_none()
                            .child(row.name.clone()),
                    )
                    .child(div().flex_1().min_w_0().child(row.value.clone()))
                    .child(
                        IconButton::new(
                            ("job-env-remove", key as usize),
                            Icon::Trash,
                            cx.tr(Text::RemoveEnvVar),
                        )
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_job_env(key, cx))),
                    ),
            )
            .children(message_line(message, cx))
            .into_any_element()
    }

    /// Renders the job form that replaces the tab's header, search and list.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The form, or nothing when it is closed.
    pub(super) fn render_job_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let banner = self.render_jobs_banner(cx);
        let Some(form) = self.jobs.form.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let language = cx.language();
        let problems = form.draft(cx).problems();
        let can_save = problems.is_empty();
        let touched = form.touched();
        let shown: Vec<Problem> = problems
            .into_iter()
            .filter(|problem| touched.shows(problem))
            .collect();
        let message =
            |field: Field| first_message(&shown, language, |problem| problem.field() == field);
        let count = form.steps.len();
        let steps: Vec<AnyElement> = form
            .steps
            .iter()
            .enumerate()
            .map(|(index, card)| self.render_step_card(index, count, card, &shown, cx))
            .collect();
        let variables: Vec<AnyElement> = form
            .variables
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_variable_row(index, row, &shown, cx))
            .collect();
        let env: Vec<AnyElement> = form
            .env
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_env_row(index, row, &shown, cx))
            .collect();
        let entity = cx.entity().downgrade();
        let modes = [Text::ModeVisible, Text::ModeBackground]
            .into_iter()
            .map(|option| SharedString::from(cx.tr(option)))
            .collect();
        let mode = usize::from(form.mode == Mode::Background);
        let kinds = [Text::ScheduleOff, Text::ScheduleEvery, Text::ScheduleCron]
            .into_iter()
            .map(|option| SharedString::from(cx.tr(option)))
            .collect();
        let units = [Text::UnitMinutes, Text::UnitHours, Text::UnitDays]
            .into_iter()
            .map(|option| SharedString::from(cx.tr(option)))
            .collect();
        let kind = form.schedule_kind;
        let unit = UNITS
            .iter()
            .position(|unit| *unit == form.unit)
            .unwrap_or(0);
        let schedule_message = message(Field::Schedule).or_else(|| {
            form.next_run(language, cx)
                .map(|line| FieldMessage::Hint(line.into()))
        });
        let (amount, cron) = (form.amount.clone(), form.cron.clone());
        let (on_kind, on_unit) = (cx.entity().downgrade(), cx.entity().downgrade());
        let editing = form.editing;
        let title = if editing.is_some() {
            Text::EditJob
        } else {
            Text::NewJob
        };
        let saving = self.jobs.saving;
        div()
            .key_context(FORM_CONTEXT)
            .track_focus(&form.focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &SaveJob, window, cx| this.save_job_form(window, cx)))
            .on_action(
                cx.listener(|this, _: &CancelJob, window, cx| this.cancel_job_form(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextJobField, window, cx| {
                this.move_job_field(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousJobField, window, cx| {
                this.move_job_field(false, window, cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S4))
                    .h(px(size::TAB_STRIP))
                    .px(px(spacing::S8))
                    .child(
                        IconButton::new("job-form-back", Icon::ChevronLeft, cx.tr(Text::Back))
                            .size(ButtonSize::Small)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.cancel_job_form(window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(font_size::BASE))
                            .font_weight(FontWeight(font_weight::SEMIBOLD))
                            .text_color(theme.text.primary.hsla())
                            .child(cx.tr(title)),
                    ),
            )
            .children(banner)
            .child(
                div()
                    .id("job-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S12))
                    .px(px(spacing::S12))
                    .pb(px(spacing::S12))
                    .child(
                        LabeledField::new(cx.tr(Text::Name), form.name.clone())
                            .message(message(Field::Name)),
                    )
                    .child(
                        LabeledField::new(cx.tr(Text::Description), form.description.clone())
                            .message(message(Field::Description)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(spacing::S6))
                            .child(form_label(cx.tr(Text::JobSteps), cx))
                            .children(message_line(message(Field::Steps), cx))
                            .children(steps)
                            .child(
                                div().flex().child(
                                    Button::new("job-add-step", cx.tr(Text::AddStep))
                                        .variant(ButtonVariant::Ghost)
                                        .size(ButtonSize::Small)
                                        .icon(Icon::Plus)
                                        .disabled(count >= MAX_STEPS)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_job_step(window, cx)
                                        })),
                                ),
                            ),
                    )
                    .when(!variables.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(spacing::S6))
                                .child(form_label(cx.tr(Text::JobVariables), cx))
                                .children(message_line(
                                    Some(FieldMessage::Hint(cx.tr(Text::JobVariablesHint).into())),
                                    cx,
                                ))
                                .children(variables),
                        )
                    })
                    .child(
                        LabeledField::new(cx.tr(Text::JobFolder), form.cwd.clone())
                            .message(message(Field::Cwd)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(spacing::S6))
                            .child(form_label(cx.tr(Text::JobEnvironment), cx))
                            .children(env)
                            .children(message_line(message(Field::Environment), cx))
                            .child(
                                div().flex().child(
                                    Button::new("job-add-env", cx.tr(Text::AddEnvVar))
                                        .variant(ButtonVariant::Ghost)
                                        .size(ButtonSize::Small)
                                        .icon(Icon::Plus)
                                        .disabled(form.env.len() >= MAX_ENV)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_job_env(window, cx)
                                        })),
                                ),
                            ),
                    )
                    .child(LabeledField::new(
                        cx.tr(Text::JobRunIn),
                        Segmented::new("job-mode", modes, mode).on_select(move |index, _, cx| {
                            entity
                                .update(cx, |this, cx| this.set_job_mode(*index, cx))
                                .ok();
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(spacing::S6))
                            .child(form_label(cx.tr(Text::JobSchedule), cx))
                            .child(
                                Segmented::new("job-schedule", kinds, kind.index()).on_select(
                                    move |index, window, cx| {
                                        on_kind
                                            .update(cx, |this, cx| {
                                                this.set_schedule_kind(*index, window, cx)
                                            })
                                            .ok();
                                    },
                                ),
                            )
                            .when(kind == ScheduleKind::Every, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(spacing::S6))
                                        .child(div().w(px(RETRIES_WIDTH)).child(amount))
                                        .child(
                                            Segmented::new("job-schedule-unit", units, unit)
                                                .on_select(move |index, _, cx| {
                                                    on_unit
                                                        .update(cx, |this, cx| {
                                                            this.set_schedule_unit(*index, cx)
                                                        })
                                                        .ok();
                                                }),
                                        ),
                                )
                            })
                            .when(kind == ScheduleKind::Cron, |el| {
                                el.child(cron).children(message_line(
                                    Some(FieldMessage::Hint(cx.tr(Text::CronHint).into())),
                                    cx,
                                ))
                            })
                            .children(message_line(schedule_message, cx)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(spacing::S8))
                    .px(px(spacing::S12))
                    .py(px(spacing::S8))
                    .border_t_1()
                    .border_color(theme.border.subtle.hsla())
                    .child(div().when_some(editing, |el, uid| {
                        el.child(
                            Button::new("job-delete", cx.tr(Text::Delete))
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Small)
                                .icon(Icon::Trash)
                                .disabled(saving)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ask_job(JobConfirm::Delete(uid), window, cx)
                                })),
                        )
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(spacing::S6))
                            .child(
                                Button::new("job-cancel", cx.tr(Text::Cancel))
                                    .variant(ButtonVariant::Secondary)
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_job_form(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("job-save", cx.tr(Text::Save))
                                    .variant(ButtonVariant::Primary)
                                    .size(ButtonSize::Small)
                                    .disabled(!can_save || saving)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_job_form(window, cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn deploy() -> Job {
        let (_, mut job) = seed_job(Seed::New, JobUid::from_bytes([7; 16]), Language::En);
        job.name = "Deploy".to_string();
        job.steps = vec![
            Step::new("make {{target}}"),
            Step {
                command: "curl {{host}}".to_string(),
                policy: Policy::Retry(3),
            },
        ];
        job.variables = vec![
            Variable {
                name: "target".to_string(),
                default: Some("all".to_string()),
                secret: false,
                last: Some("release".to_string()),
            },
            Variable {
                name: "host".to_string(),
                default: Some("example.com".to_string()),
                secret: false,
                last: None,
            },
        ];
        job.schedule = Schedule::Cron("0 9 * * 1".to_string());
        job.created_ms = 1_000;
        job.updated_ms = 2_000;
        job
    }

    #[test]
    fn a_new_job_starts_with_one_empty_step_and_its_errors_wait() {
        let (editing, job) = seed_job(Seed::New, JobUid::from_bytes([1; 16]), Language::En);
        assert_eq!(editing, None);
        assert_eq!(job.steps, vec![Step::new("")]);
        let problems = job.problems();
        assert_eq!(problems, vec![Problem::NameEmpty, Problem::CommandEmpty(0)]);
        let fresh = Touched::default();
        assert!(problems.iter().all(|problem| !fresh.shows(problem)));
        let typed = Touched {
            name: true,
            ..Touched::default()
        };
        assert!(typed.shows(&Problem::NameEmpty));
        assert!(!typed.shows(&Problem::CommandEmpty(0)));
        let tried = Touched {
            tried: true,
            ..Touched::default()
        };
        assert!(problems.iter().all(|problem| tried.shows(problem)));
    }

    #[test]
    fn only_empty_field_errors_wait_for_an_edit() {
        let fresh = Touched {
            commands: vec![false, true],
            env_names: vec![true],
            ..Touched::default()
        };
        assert!(!fresh.shows(&Problem::NoSteps));
        assert!(!fresh.shows(&Problem::CommandEmpty(0)));
        assert!(fresh.shows(&Problem::CommandEmpty(1)));
        assert!(!fresh.shows(&Problem::CommandEmpty(5)));
        assert!(fresh.shows(&Problem::EnvNameEmpty(0)));
        assert!(fresh.shows(&Problem::NameTooLong));
        assert!(fresh.shows(&Problem::CommandMultiline(0)));
        assert!(fresh.shows(&Problem::EnvNameInvalid(3)));
        assert!(fresh.shows(&Problem::CwdRelative));
        let interval = Problem::Schedule(rustle_jobs::ScheduleError::Interval);
        assert!(!fresh.shows(&interval));
        assert!(fresh.shows(&Problem::ScheduleWithSecret));
        assert!(fresh.shows(&Problem::ScheduleNeedsDefault(0)));
        let typed = Touched {
            schedule: true,
            ..Touched::default()
        };
        assert!(typed.shows(&interval));
    }

    #[test]
    fn editing_keeps_the_job_and_duplicating_makes_an_unscheduled_copy() {
        let original = deploy();
        let (editing, edited) = seed_job(
            Seed::Edit(original.clone()),
            JobUid::from_bytes([9; 16]),
            Language::En,
        );
        assert_eq!(editing, Some(original.uid));
        assert_eq!(edited, original);
        let fresh = JobUid::from_bytes([9; 16]);
        let (editing, copy) = seed_job(Seed::Duplicate(original.clone()), fresh, Language::Es);
        assert_eq!(editing, None);
        assert_eq!(copy.uid, fresh);
        assert_eq!(copy.name, "Deploy (copia)");
        assert_eq!(copy.schedule, Schedule::Off);
        assert_eq!((copy.created_ms, copy.updated_ms), (0, 0));
        assert_eq!(copy.steps, original.steps);
        assert_eq!(copy.variables[0].default.as_deref(), Some("all"));
        assert_eq!(copy.variables[0].last, None);
        let (_, english) = seed_job(Seed::Duplicate(original), fresh, Language::En);
        assert_eq!(english.name, "Deploy copy");
    }

    #[test]
    fn retry_counts_come_from_the_text_and_bad_ones_are_reported() {
        assert_eq!(card_policy(PolicyKind::Stop, "9"), Policy::Stop);
        assert_eq!(card_policy(PolicyKind::Continue, ""), Policy::Continue);
        assert_eq!(card_policy(PolicyKind::Retry, " 3 "), Policy::Retry(3));
        for bad in ["", "abc", "-1", "300"] {
            assert_eq!(card_policy(PolicyKind::Retry, bad), Policy::Retry(0));
        }
        let mut job = deploy();
        job.steps[1].policy = card_policy(PolicyKind::Retry, "abc");
        assert_eq!(job.problems(), vec![Problem::RetriesOutOfRange(1)]);
        job.steps[1].policy = card_policy(PolicyKind::Retry, "11");
        assert_eq!(job.problems(), vec![Problem::RetriesOutOfRange(1)]);
        assert_eq!(PolicyKind::of(Policy::Retry(4)).index(), 2);
        assert_eq!(PolicyKind::of(Policy::Continue).index(), 1);
    }

    #[test]
    fn messages_go_under_the_part_that_owns_them() {
        let problems = vec![
            Problem::CommandEmpty(0),
            Problem::RetriesOutOfRange(1),
            Problem::EnvNameReserved(0),
        ];
        let message = |owns: &dyn Fn(&Problem) -> bool| {
            first_message(&problems, Language::En, owns).map(|message| match message {
                FieldMessage::Error(text) | FieldMessage::Hint(text) => text.to_string(),
            })
        };
        assert!(message(&|problem| command_problem(problem, 0)).is_some());
        assert!(message(&|problem| command_problem(problem, 1)).is_none());
        assert!(message(&|problem| retries_problem(problem, 1)).is_some());
        assert!(message(&|problem| retries_problem(problem, 0)).is_none());
        assert!(message(&|problem| problem.field() == Field::EnvName(0)).is_some());
        assert!(message(&|problem| problem.field() == Field::Name).is_none());
        assert_eq!(
            message(&|problem| command_problem(problem, 0)),
            Some(Problem::CommandEmpty(0).message(Language::En))
        );
    }

    #[test]
    fn save_stays_off_while_any_problem_stands() {
        let mut job = deploy();
        assert!(job.problems().is_empty());
        job.cwd = "relative/path".to_string();
        assert_eq!(job.problems(), vec![Problem::CwdRelative]);
        job.cwd = "~/work".to_string();
        job.env = vec![EnvVar {
            name: "RUSTLE_MODE".to_string(),
            value: "/bin".to_string(),
        }];
        assert_eq!(job.problems(), vec![Problem::EnvNameReserved(0)]);
        job.env[0].name = "API_URL".to_string();
        assert!(job.problems().is_empty());
    }
}
