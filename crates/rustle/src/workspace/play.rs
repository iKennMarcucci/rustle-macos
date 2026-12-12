use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, IntoElement, KeyBinding,
    ParentElement, SharedString, Styled, Subscription, Window, actions, div, prelude::*, px,
};
use rustle_core::format;
use rustle_core::i18n::{Language, Text, text};
use rustle_core::metrics::{font_size, spacing};
use rustle_jobs::{Job, MIN_MASKED_CHARS, Trigger, ValueProblem, Variable, value_problem};
use rustle_ui::button::{Button, ButtonVariant};
use rustle_ui::input::{InputEvent, TextInput};
use rustle_ui::overlay::Modal;
use rustle_ui::state::{ToHsla, UiExt};

use super::Workspace;
use crate::jobs::center::JobCenter;

const PLAY_CONTEXT: &str = "JobPlay";
const MAX_TAB_HOPS: usize = 128;

actions!(
    play,
    [RunPlay, SubmitPlayField, NextPlayField, PreviousPlayField]
);

struct PlayField {
    name: String,
    secret: bool,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

pub(super) struct PlayDialog {
    job: Job,
    fields: Vec<PlayField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FieldNote {
    Error(String),
    Hint(String),
}

/// Binds Enter, ⌘↩ and Tab inside the run dialog.
///
/// # Arguments
/// * `cx` - Application context.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", SubmitPlayField, Some(PLAY_CONTEXT)),
        KeyBinding::new("cmd-enter", RunPlay, Some(PLAY_CONTEXT)),
        KeyBinding::new("tab", NextPlayField, Some(PLAY_CONTEXT)),
        KeyBinding::new("shift-tab", PreviousPlayField, Some(PLAY_CONTEXT)),
    ]);
}

/// Picks the value a variable's field starts with.
///
/// # Arguments
/// * `variable` - The variable.
///
/// # Returns
/// Empty for a secret, else the last value typed, else the default.
pub(super) fn starting_value(variable: &Variable) -> String {
    if variable.secret {
        return String::new();
    }
    variable
        .last
        .clone()
        .or_else(|| variable.default.clone())
        .unwrap_or_default()
}

/// Says what to show under a field.
///
/// # Arguments
/// * `language` - The display language.
/// * `value` - The field's text.
/// * `secret` - True for a secret variable.
///
/// # Returns
/// The problem with the value, else a hint for secrets, else `None`.
pub(super) fn field_note(language: Language, value: &str, secret: bool) -> Option<FieldNote> {
    match value_problem(value) {
        Some(ValueProblem::Empty) | None => {}
        Some(problem) => return Some(FieldNote::Error(problem.message(language))),
    }
    if !secret {
        return None;
    }
    let short = !value.is_empty() && value.chars().count() < MIN_MASKED_CHARS;
    let hint = if short {
        Text::ShortSecret
    } else {
        Text::SecretNotSaved
    };
    Some(FieldNote::Hint(text(language, hint).to_string()))
}

/// Tells whether every value may be used.
///
/// # Arguments
/// * `values` - The fields' texts.
///
/// # Returns
/// True when no value is empty, too long or on several lines.
pub(super) fn values_ready<'a>(mut values: impl Iterator<Item = &'a str>) -> bool {
    values.all(|value| value_problem(value).is_none())
}

impl PlayDialog {
    /// Reads the fields' values.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// Name and value pairs, in field order.
    fn values(&self, cx: &App) -> Vec<(String, String)> {
        self.fields
            .iter()
            .map(|field| (field.name.clone(), field.input.read(cx).text().to_string()))
            .collect()
    }

    /// Tells whether the job can run with the fields as they are.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// True when every value may be used.
    fn ready(&self, cx: &App) -> bool {
        values_ready(self.fields.iter().map(|field| field.input.read(cx).text()))
    }
}

impl Workspace {
    /// Opens the dialog that asks for a job's variables and focuses its first field.
    ///
    /// # Arguments
    /// * `job` - The job.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn open_play_dialog(
        &mut self,
        job: Job,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields: Vec<PlayField> = job
            .variables()
            .into_iter()
            .map(|variable| {
                let value = starting_value(&variable);
                let secret = variable.secret;
                let input = cx.new(|cx| {
                    let input = TextInput::new(variable.name.clone(), cx).mono();
                    let mut input = if secret { input.masked() } else { input };
                    input.set_text_selected(&value, cx);
                    input
                });
                let subscription = cx
                    .subscribe(&input, |_: &mut Workspace, _, _: &InputEvent, cx| {
                        cx.notify()
                    });
                PlayField {
                    name: variable.name,
                    secret,
                    input,
                    _subscription: subscription,
                }
            })
            .collect();
        if let Some(first) = fields.first() {
            first.input.focus_handle(cx).focus(window, cx);
        }
        self.runs.play = Some(PlayDialog { job, fields });
        cx.notify();
    }

    /// Closes the run dialog without running.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_play_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.runs.play = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Runs the job with the dialog's values and remembers the ones that are not secret.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn confirm_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.runs.play.as_ref() else {
            return;
        };
        if !dialog.ready(cx) {
            return;
        }
        let values = dialog.values(cx);
        let remembered: Vec<(String, String)> = dialog
            .fields
            .iter()
            .zip(&values)
            .filter(|(field, _)| !field.secret)
            .map(|(_, value)| value.clone())
            .collect();
        let job = dialog.job.clone();
        self.runs.play = None;
        if !remembered.is_empty() {
            JobCenter::remember(cx, job.uid, remembered).detach();
        }
        self.focus_active(window, cx);
        self.start_run(job, values, Trigger::Manual, window, cx);
        cx.notify();
    }

    /// Runs on Enter in a field; Enter on a button is left to the button.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn submit_play_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_field = self.runs.play.as_ref().is_some_and(|dialog| {
            dialog
                .fields
                .iter()
                .any(|field| field.input.focus_handle(cx).is_focused(window))
        });
        if in_field {
            self.confirm_play(window, cx);
        } else {
            cx.propagate();
        }
    }

    /// Moves the focus to the next or previous control of the dialog.
    ///
    /// # Arguments
    /// * `forward` - True for the next control.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn move_play_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.runs.modal_focus.clone();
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

    /// Renders the run dialog.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The dialog, or `None` when it is closed.
    pub(super) fn render_play_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.runs.play.as_ref()?;
        let theme = cx.theme().clone();
        let language = cx.language();
        let ready = dialog.ready(cx);
        let fields = dialog.fields.iter().map(|field| {
            let note = field_note(language, field.input.read(cx).text(), field.secret);
            let (line, color) = match note {
                Some(FieldNote::Error(line)) => (Some(line), theme.status.error),
                Some(FieldNote::Hint(line)) => (Some(line), theme.text.tertiary),
                None => (None, theme.text.tertiary),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(spacing::S4))
                .child(
                    div()
                        .text_size(px(font_size::SM))
                        .text_color(theme.text.secondary.hsla())
                        .child(field.name.clone()),
                )
                .child(field.input.clone())
                .children(line.map(|line| {
                    div()
                        .text_size(px(font_size::SM))
                        .text_color(color.hsla())
                        .child(line)
                }))
        });
        let entity = cx.entity().downgrade();
        let modal = Modal::new(
            "job-play",
            SharedString::from(format::play_title(language, &dialog.job.name)),
            cx.tr(Text::PlayBody),
            move |window, cx| {
                entity
                    .update(cx, |this, cx| this.close_play_dialog(window, cx))
                    .ok();
            },
        )
        .focus(self.runs.modal_focus.clone())
        .content(
            div()
                .flex()
                .flex_col()
                .gap(px(spacing::S12))
                .children(fields),
        )
        .action(
            Button::new("job-play-cancel", cx.tr(Text::Cancel))
                .variant(ButtonVariant::Secondary)
                .on_click(cx.listener(|this, _, window, cx| this.close_play_dialog(window, cx))),
        )
        .action(
            Button::new("job-play-run", cx.tr(Text::RunJob))
                .variant(ButtonVariant::Primary)
                .disabled(!ready)
                .on_click(cx.listener(|this, _, window, cx| this.confirm_play(window, cx))),
        );
        Some(
            div()
                .key_context(PLAY_CONTEXT)
                .on_action(
                    cx.listener(|this, _: &RunPlay, window, cx| this.confirm_play(window, cx)),
                )
                .on_action(cx.listener(|this, _: &SubmitPlayField, window, cx| {
                    this.submit_play_field(window, cx)
                }))
                .on_action(cx.listener(|this, _: &NextPlayField, window, cx| {
                    this.move_play_field(true, window, cx)
                }))
                .on_action(cx.listener(|this, _: &PreviousPlayField, window, cx| {
                    this.move_play_field(false, window, cx)
                }))
                .child(modal)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(default: Option<&str>, last: Option<&str>, secret: bool) -> Variable {
        Variable {
            name: "target".to_string(),
            default: default.map(str::to_string),
            secret,
            last: last.map(str::to_string),
        }
    }

    #[test]
    fn fields_start_with_the_last_value_then_the_default_and_secrets_empty() {
        assert_eq!(
            starting_value(&variable(Some("staging"), None, false)),
            "staging"
        );
        assert_eq!(
            starting_value(&variable(Some("staging"), Some("prod"), false)),
            "prod"
        );
        assert_eq!(starting_value(&variable(None, None, false)), "");
        assert_eq!(starting_value(&variable(Some("x"), Some("y"), true)), "");
    }

    #[test]
    fn run_waits_until_every_value_is_usable() {
        assert!(values_ready(["a", "b"].into_iter()));
        assert!(values_ready(std::iter::empty()));
        assert!(!values_ready(["a", ""].into_iter()));
        assert!(!values_ready(["a\nb"].into_iter()));
        let long = "x".repeat(5000);
        assert!(!values_ready([long.as_str()].into_iter()));
    }

    #[test]
    fn notes_explain_problems_and_how_secrets_are_kept() {
        assert_eq!(field_note(Language::En, "", false), None);
        assert_eq!(field_note(Language::En, "prod", false), None);
        assert!(matches!(
            field_note(Language::Es, "a\nb", false),
            Some(FieldNote::Error(_))
        ));
        assert_eq!(
            field_note(Language::En, "", true),
            Some(FieldNote::Hint("Secret · not saved".to_string()))
        );
        assert_eq!(
            field_note(Language::Es, "abc", true),
            Some(FieldNote::Hint(
                "Con menos de 4 caracteres no se oculta en el registro".to_string()
            ))
        );
        assert_eq!(
            field_note(Language::En, "abcd", true),
            Some(FieldNote::Hint("Secret · not saved".to_string()))
        );
    }
}
