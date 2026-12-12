use std::path::Path;

use gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyBinding, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    Styled, Subscription, Window, actions, div, prelude::*, px,
};
use rustle_alias::{
    Alias, Problem, SaveError, delete, description_problem, name_problem, save, value_problem,
};
use rustle_core::format;
use rustle_core::i18n::{Language, Text, text};
use rustle_core::metrics::{font_size, font_weight, size, spacing};
use rustle_pty::home_dir;
use rustle_store::FileAliasFs;
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton};
use rustle_ui::field::{Field, FieldMessage};
use rustle_ui::icon::{Icon, IconView};
use rustle_ui::input::{InputEvent, TextInput};
use rustle_ui::list::ListRow;
use rustle_ui::overlay::{MenuEntry, Modal, PopoverMenu, ToastKind};
use rustle_ui::state::{ToHsla, UiExt};

use super::Workspace;
use super::history::{folded_contains, section};
use super::rc::{RcPanel, read_user_rc, should_offer};
use crate::aliases::{AliasBook, RcEntry};

const FORM_CONTEXT: &str = "AliasForm";
const SHELL_FOLD_AT: usize = 20;

actions!(aliases, [SaveAlias, CancelAlias, NextField, PreviousField]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AliasRow {
    Managed(String),
    Shell(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AliasConfirm {
    Delete(String),
    Discard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
    Save {
        previous: Option<String>,
        alias: Alias,
    },
    Delete(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Note {
    Problem(Problem),
    HidesCommand,
    ReplacesShellAlias,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormField {
    Name,
    Command,
    Description,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FormNotes {
    name: Option<Note>,
    command: Option<Note>,
    description: Option<Note>,
}

impl FormNotes {
    /// Tells whether nothing keeps the alias from being saved.
    ///
    /// # Returns
    /// True when no field has an error; hints do not count.
    fn can_save(&self) -> bool {
        [&self.name, &self.command, &self.description]
            .iter()
            .all(|note| !matches!(note, Some(Note::Problem(_))))
    }
}

struct Failure {
    change: Change,
    message: String,
}

struct AliasForm {
    previous: Option<Alias>,
    name: Entity<TextInput>,
    command: Entity<TextInput>,
    description: Entity<TextInput>,
    name_edited: bool,
    command_edited: bool,
    tried: bool,
    _subscriptions: Vec<Subscription>,
}

impl AliasForm {
    /// Returns the inputs in Tab order.
    ///
    /// # Returns
    /// Name, command and description.
    fn inputs(&self) -> [&Entity<TextInput>; 3] {
        [&self.name, &self.command, &self.description]
    }

    /// Builds the alias the form describes.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The alias, with the name and description trimmed and the command kept as typed.
    fn draft(&self, cx: &App) -> Alias {
        Alias::new(
            self.name.read(cx).text().trim(),
            self.command.read(cx).text(),
            Some(self.description.read(cx).text()),
        )
    }

    /// Tells whether the form differs from what it opened with.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// True when closing it would lose typing.
    fn dirty(&self, cx: &App) -> bool {
        let draft = self.draft(cx);
        match &self.previous {
            Some(previous) => draft != *previous,
            None => {
                !draft.name.is_empty() || !draft.value.is_empty() || draft.description.is_some()
            }
        }
    }
}

pub(super) struct AliasTab {
    form: Option<AliasForm>,
    row_menu: Option<(AliasRow, Point<Pixels>)>,
    confirm: Option<AliasConfirm>,
    modal_focus: FocusHandle,
    shell_open: Option<bool>,
    failure: Option<Failure>,
    saving: bool,
    retired: Vec<Alias>,
    rc: RcPanel,
}

impl AliasTab {
    /// Creates the Alias tab state with the list showing.
    ///
    /// # Arguments
    /// * `modal_focus` - The handle confirmations focus to receive Escape.
    ///
    /// # Returns
    /// No form, menu or confirmation open.
    pub(super) fn new(modal_focus: FocusHandle) -> Self {
        Self {
            form: None,
            row_menu: None,
            confirm: None,
            modal_focus,
            shell_open: None,
            failure: None,
            saving: false,
            retired: Vec::new(),
            rc: RcPanel::default(),
        }
    }

    /// Returns the startup files and the dialog that edits them.
    ///
    /// # Returns
    /// The panel.
    pub(super) fn rc(&self) -> &RcPanel {
        &self.rc
    }

    /// Returns the startup files and the dialog that edits them, to change.
    ///
    /// # Returns
    /// The panel.
    pub(super) fn rc_mut(&mut self) -> &mut RcPanel {
        &mut self.rc
    }

    /// Returns the handle the tab's dialogs focus to receive Escape.
    ///
    /// # Returns
    /// A clone of the handle.
    pub(super) fn modal_focus(&self) -> FocusHandle {
        self.modal_focus.clone()
    }

    /// Focuses the dialogs' handle so Escape reaches the open dialog.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn focus_modal(&self, window: &mut Window, cx: &mut App) {
        self.modal_focus.focus(window, cx);
    }

    /// Tells whether the form replaces the list.
    ///
    /// # Returns
    /// True while an alias is created or edited.
    pub(super) fn editing(&self) -> bool {
        self.form.is_some()
    }
}

/// Binds Enter, Escape and Tab inside the alias form.
///
/// # Arguments
/// * `cx` - Application context.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", SaveAlias, Some(FORM_CONTEXT)),
        KeyBinding::new("escape", CancelAlias, Some(FORM_CONTEXT)),
        KeyBinding::new("tab", NextField, Some(FORM_CONTEXT)),
        KeyBinding::new("shift-tab", PreviousField, Some(FORM_CONTEXT)),
    ]);
}

/// Checks the name typed in the form.
///
/// # Arguments
/// * `name` - The trimmed name.
/// * `previous` - The name being edited, or `None` for a new alias.
/// * `managed` - The aliases Rustle manages.
/// * `shell` - The aliases the focused shell reports.
/// * `names_command` - True when the shell already runs a command, builtin or function by that name.
///
/// # Returns
/// An error, a hint, or `None`.
pub(super) fn name_note(
    name: &str,
    previous: Option<&str>,
    managed: &[Alias],
    shell: &[(String, String)],
    names_command: bool,
) -> Option<Note> {
    if let Some(problem) = name_problem(name) {
        return Some(Note::Problem(problem));
    }
    if managed
        .iter()
        .any(|alias| alias.name == name && Some(alias.name.as_str()) != previous)
    {
        return Some(Note::Problem(Problem::Duplicate));
    }
    let managed_name = managed.iter().any(|alias| alias.name == name);
    if !managed_name && shell.iter().any(|(shell_name, _)| shell_name == name) {
        return Some(Note::ReplacesShellAlias);
    }
    names_command.then_some(Note::HidesCommand)
}

/// Hides the "empty" errors until the user has typed in the field or tried to save.
///
/// # Arguments
/// * `note` - The field's note.
/// * `shown` - True once empty errors may show.
///
/// # Returns
/// The note to show.
pub(super) fn visible_note(note: Option<Note>, shown: bool) -> Option<Note> {
    match note {
        Some(Note::Problem(Problem::EmptyName | Problem::EmptyValue)) if !shown => None,
        other => other,
    }
}

/// Describes a problem with an alias in the user's language.
///
/// # Arguments
/// * `language` - The display language.
/// * `problem` - The problem.
///
/// # Returns
/// The message.
pub(super) fn problem_text(language: Language, problem: &Problem) -> String {
    let key = match problem {
        Problem::BadCharacter(character) => {
            return format::alias_bad_character(language, *character);
        }
        Problem::BadStart(character) => return format::alias_bad_start(language, *character),
        Problem::EmptyName => Text::AliasEmptyName,
        Problem::NameTooLong => Text::AliasNameTooLong,
        Problem::ReservedWord => Text::AliasReservedWord,
        Problem::Duplicate => Text::AliasDuplicate,
        Problem::EmptyValue => Text::AliasEmptyCommand,
        Problem::ValueTooLong => Text::AliasCommandTooLong,
        Problem::MultilineValue | Problem::MultilineDescription => Text::AliasOneLine,
        Problem::DescriptionTooLong => Text::AliasDescriptionTooLong,
    };
    text(language, key).to_string()
}

/// Turns a note into the line under a field.
///
/// # Arguments
/// * `language` - The display language.
/// * `note` - The note.
/// * `name` - The trimmed name, quoted by the hints.
///
/// # Returns
/// An error or a hint.
fn note_message(language: Language, note: &Note, name: &str) -> FieldMessage {
    match note {
        Note::Problem(problem) => FieldMessage::Error(problem_text(language, problem).into()),
        Note::HidesCommand => {
            FieldMessage::Hint(format::alias_hides_command(language, name).into())
        }
        Note::ReplacesShellAlias => {
            FieldMessage::Hint(format::alias_replaces_shell_alias(language, name).into())
        }
    }
}

/// Picks the managed aliases that pass the search.
///
/// # Arguments
/// * `aliases` - The managed aliases, in file order.
/// * `query` - The trimmed search text.
///
/// # Returns
/// The aliases whose name, command or description contains the query.
pub(super) fn managed_matches<'a>(aliases: &'a [Alias], query: &str) -> Vec<&'a Alias> {
    aliases
        .iter()
        .filter(|alias| {
            folded_contains(&alias.name, query)
                || folded_contains(&alias.value, query)
                || alias
                    .description
                    .as_deref()
                    .is_some_and(|description| folded_contains(description, query))
        })
        .collect()
}

/// Picks the shell's own aliases that Rustle does not manage and that pass the search.
///
/// # Arguments
/// * `shell` - The aliases the shell reports.
/// * `managed` - The aliases Rustle manages.
/// * `retired` - Aliases Rustle removed, which the shell keeps until its next prompt.
/// * `query` - The trimmed search text.
///
/// # Returns
/// Name and command pairs sorted by name.
pub(super) fn shell_matches<'a>(
    shell: &'a [(String, String)],
    managed: &[Alias],
    retired: &[Alias],
    query: &str,
) -> Vec<&'a (String, String)> {
    let mut rows: Vec<&(String, String)> = shell
        .iter()
        .filter(|(name, value)| {
            !managed.iter().any(|alias| &alias.name == name)
                && !retired
                    .iter()
                    .any(|alias| &alias.name == name && &alias.value == value)
                && (folded_contains(name, query) || folded_contains(value, query))
        })
        .collect();
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    rows
}

/// Tells whether the shell section is open.
///
/// # Arguments
/// * `choice` - What the user last chose, if anything.
/// * `count` - How many shell aliases there are.
/// * `searching` - True while the search has text.
///
/// # Returns
/// Open while searching, else the user's choice, else open up to 20 entries.
pub(super) fn shell_section_open(choice: Option<bool>, count: usize, searching: bool) -> bool {
    searching || choice.unwrap_or(count <= SHELL_FOLD_AT)
}

/// Returns what play types into the editor.
///
/// # Arguments
/// * `name` - The alias name.
///
/// # Returns
/// The name and a space, ready for arguments.
pub(super) fn play_text(name: &str) -> String {
    format!("{name} ")
}

/// Writes a change to the alias file.
///
/// # Arguments
/// * `change` - The save or delete.
/// * `home` - The home folder.
///
/// # Returns
/// The managed aliases as the file holds them afterwards.
///
/// # Errors
/// Returns the problems with the alias, or why the file could not be read or written.
fn run_change(change: &Change, home: &Path) -> Result<Vec<Alias>, SaveError> {
    let file = match change {
        Change::Save { previous, alias } => {
            save(&FileAliasFs, home, previous.as_deref(), alias.clone())?
        }
        Change::Delete(name) => delete(&FileAliasFs, home, name).map_err(SaveError::Fs)?,
    };
    Ok(file.aliases().into_iter().cloned().collect())
}

impl Workspace {
    /// Returns the aliases the focused pane's shell reported at its last prompt.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// Name and command pairs, empty without an integrated shell.
    fn focused_shell_aliases(&self, cx: &App) -> Vec<(String, String)> {
        self.active_pane()
            .map(|pane| pane.read(cx).shell_aliases())
            .unwrap_or_default()
    }

    /// Opens the alias form in place of the list.
    ///
    /// # Arguments
    /// * `previous` - The alias to edit, or `None` for a new one.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn open_alias_form(
        &mut self,
        previous: Option<Alias>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = previous.clone().unwrap_or_else(|| Alias::new("", "", None));
        let make = |placeholder: Text, value: &str, mono: bool, cx: &mut Context<Self>| {
            let placeholder = cx.tr(placeholder);
            cx.new(|cx| {
                let input = TextInput::new(placeholder, cx);
                let mut input = if mono { input.mono() } else { input };
                input.set_text(value, cx);
                input
            })
        };
        let name = make(Text::AliasNamePlaceholder, &initial.name, true, cx);
        let command = make(Text::AliasCommandPlaceholder, &initial.value, true, cx);
        let description = make(
            Text::DescriptionPlaceholder,
            initial.description.as_deref().unwrap_or_default(),
            false,
            cx,
        );
        let subscriptions = [
            (&name, FormField::Name),
            (&command, FormField::Command),
            (&description, FormField::Description),
        ]
        .into_iter()
        .map(|(input, field)| {
            cx.subscribe(input, move |this: &mut Self, _, _: &InputEvent, cx| {
                this.alias_input_changed(field, cx)
            })
        })
        .collect();
        name.focus_handle(cx).focus(window, cx);
        self.aliases.form = Some(AliasForm {
            previous,
            name,
            command,
            description,
            name_edited: false,
            command_edited: false,
            tried: false,
            _subscriptions: subscriptions,
        });
        self.aliases.failure = None;
        self.aliases.row_menu = None;
        self.refresh_invalid(cx);
        cx.notify();
    }

    /// Records which field changed and updates the error states.
    ///
    /// # Arguments
    /// * `field` - The field the user typed in.
    /// * `cx` - The view's context.
    fn alias_input_changed(&mut self, field: FormField, cx: &mut Context<Self>) {
        let Some(form) = self.aliases.form.as_mut() else {
            return;
        };
        match field {
            FormField::Name => form.name_edited = true,
            FormField::Command => form.command_edited = true,
            FormField::Description => {}
        }
        self.refresh_invalid(cx);
        cx.notify();
    }

    /// Computes the notes of every field of the open form.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The notes before hiding empty errors, or `None` without a form.
    fn form_notes(&self, cx: &App) -> Option<FormNotes> {
        let form = self.aliases.form.as_ref()?;
        let draft = form.draft(cx);
        let managed = AliasBook::aliases(cx);
        let shell = self.focused_shell_aliases(cx);
        let names_command = self
            .active_pane()
            .is_some_and(|pane| pane.read(cx).names_command(&draft.name));
        let previous = form.previous.as_ref().map(|alias| alias.name.as_str());
        Some(FormNotes {
            name: name_note(&draft.name, previous, &managed, &shell, names_command),
            command: value_problem(&draft.value).map(Note::Problem),
            description: draft
                .description
                .as_deref()
                .and_then(description_problem)
                .map(Note::Problem),
        })
    }

    /// Returns the notes the form shows, with empty errors hidden until they matter.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The visible notes, or `None` without a form.
    fn shown_notes(&self, cx: &App) -> Option<FormNotes> {
        let form = self.aliases.form.as_ref()?;
        let notes = self.form_notes(cx)?;
        Some(FormNotes {
            name: visible_note(notes.name, form.name_edited || form.tried),
            command: visible_note(notes.command, form.command_edited || form.tried),
            description: notes.description,
        })
    }

    /// Draws each input of the form in the error color while its error shows.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn refresh_invalid(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = self.shown_notes(cx) else {
            return;
        };
        let Some(form) = self.aliases.form.as_ref() else {
            return;
        };
        let pairs = [
            (form.name.clone(), notes.name),
            (form.command.clone(), notes.command),
            (form.description.clone(), notes.description),
        ];
        for (input, note) in pairs {
            let invalid = matches!(note, Some(Note::Problem(_)));
            input.update(cx, |input, cx| input.set_invalid(invalid, cx));
        }
    }

    /// Saves the form when nothing is wrong with it.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn save_alias_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.aliases.form.as_mut() else {
            return;
        };
        form.tried = true;
        self.refresh_invalid(cx);
        cx.notify();
        let ready = self.form_notes(cx).is_some_and(|notes| notes.can_save());
        let Some(form) = self.aliases.form.as_ref() else {
            return;
        };
        if !ready || self.aliases.saving {
            return;
        }
        let change = Change::Save {
            previous: form.previous.as_ref().map(|alias| alias.name.clone()),
            alias: form.draft(cx),
        };
        self.apply_alias_change(change, window, cx);
    }

    /// Closes the form, asking first when it holds changes.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn cancel_alias_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = self
            .aliases
            .form
            .as_ref()
            .is_some_and(|form| form.dirty(cx));
        if dirty {
            self.ask_alias(AliasConfirm::Discard, window, cx);
        } else {
            self.close_alias_form(window, cx);
        }
    }

    /// Closes the form and gives the terminal its focus back.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_alias_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aliases.form = None;
        self.aliases.failure = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Moves the focus to the next or previous field of the form.
    ///
    /// # Arguments
    /// * `forward` - True for the next field.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn move_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.aliases.form.as_ref() else {
            return;
        };
        let handles = form.inputs().map(|input| input.focus_handle(cx));
        let current = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(0);
        let next = if forward {
            (current + 1) % handles.len()
        } else {
            (current + handles.len() - 1) % handles.len()
        };
        handles[next].focus(window, cx);
    }

    /// Writes a save or a delete off the main thread, then updates every pane.
    ///
    /// # Arguments
    /// * `change` - The save or delete.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn apply_alias_change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        self.aliases.saving = true;
        let home = home_dir();
        let job = change.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (result, rc) = cx
                .background_executor()
                .spawn(async move { (run_change(&job, &home), read_user_rc()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.alias_change_done(change, result, rc, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Shows what a save or delete did.
    ///
    /// # Arguments
    /// * `change` - The save or delete.
    /// * `result` - The aliases afterwards, or the error.
    /// * `rc` - The startup files read after the write.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn alias_change_done(
        &mut self,
        change: Change,
        result: Result<Vec<Alias>, SaveError>,
        rc: Vec<RcEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.aliases.saving = false;
        self.aliases.rc.set_entries(rc);
        match result {
            Ok(aliases) => {
                let before = AliasBook::aliases(cx);
                let offer = matches!(change, Change::Save { .. })
                    && should_offer(before.len(), aliases.len(), self.aliases.rc.entries());
                self.aliases.retired.extend(
                    before
                        .iter()
                        .filter(|old| !aliases.iter().any(|alias| alias.name == old.name))
                        .cloned(),
                );
                AliasBook::set(cx, aliases);
                self.aliases.failure = None;
                if self.aliases.form.is_some() {
                    self.close_alias_form(window, cx);
                }
                if offer {
                    self.open_rc_dialog(true, window, cx);
                }
            }
            Err(SaveError::Invalid(problems)) => {
                AliasBook::reload(cx);
                let language = cx.language();
                if let Some(problem) = problems.first() {
                    let message = problem_text(language, problem);
                    self.toasts
                        .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
                }
            }
            Err(SaveError::Fs(error)) => {
                let message = cx.tr(Text::AliasSaveFailed);
                self.toasts
                    .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
                self.aliases.failure = Some(Failure {
                    change,
                    message: error.message,
                });
            }
        }
        self.refresh_invalid(cx);
        cx.notify();
    }

    /// Types an alias into the focused terminal, or into a new session when that one is busy.
    ///
    /// # Arguments
    /// * `name` - The alias name.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn play_alias(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = play_text(name);
        if let Some(pane) = self.active_pane().cloned()
            && pane.update(cx, |pane, cx| pane.type_command(&text, window, cx))
        {
            return;
        }
        self.new_session(false, window, cx);
        if let Some(pane) = self.active_pane().cloned() {
            pane.update(cx, |pane, _| pane.type_when_ready(&text));
        }
    }

    /// Copies a command to the clipboard.
    ///
    /// # Arguments
    /// * `command` - The command.
    /// * `cx` - The view's context.
    fn copy_alias_command(&mut self, command: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()));
        let message = cx.tr(Text::Copied);
        self.toasts.update(cx, |toasts, cx| {
            toasts.push(ToastKind::Success, message, cx)
        });
    }

    /// Opens the menu of an alias row.
    ///
    /// # Arguments
    /// * `row` - The alias.
    /// * `position` - Where the menu opens, in window coordinates.
    /// * `cx` - The view's context.
    fn open_alias_menu(&mut self, row: AliasRow, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.aliases.row_menu = Some((row, position));
        cx.notify();
    }

    /// Opens a confirmation about aliases.
    ///
    /// # Arguments
    /// * `confirm` - What would happen.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn ask_alias(&mut self, confirm: AliasConfirm, window: &mut Window, cx: &mut Context<Self>) {
        self.aliases.confirm = Some(confirm);
        self.aliases.modal_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the alias confirmation without doing anything.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn dismiss_alias_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aliases.confirm = None;
        match self.aliases.form.as_ref() {
            Some(form) => form.name.focus_handle(cx).focus(window, cx),
            None => self.focus_active(window, cx),
        }
        cx.notify();
    }

    /// Does what the alias confirmation asked about.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn accept_alias_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.aliases.confirm.take() else {
            return;
        };
        match confirm {
            AliasConfirm::Delete(name) => {
                self.apply_alias_change(Change::Delete(name), window, cx);
                match self.aliases.form.as_ref() {
                    Some(form) => form.name.focus_handle(cx).focus(window, cx),
                    None => self.focus_active(window, cx),
                }
            }
            AliasConfirm::Discard => self.close_alias_form(window, cx),
        }
        cx.notify();
    }

    /// Runs the change that failed again.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn retry_alias_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.aliases.saving {
            return;
        }
        if let Some(failure) = self.aliases.failure.take() {
            self.apply_alias_change(failure.change, window, cx);
        }
        cx.notify();
    }

    /// Lists the actions of an alias row.
    ///
    /// # Arguments
    /// * `row` - The alias.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// Type, edit, copy and delete for Rustle's aliases; type and copy for the shell's.
    fn alias_entries(&self, row: &AliasRow, cx: &Context<Self>) -> Vec<MenuEntry> {
        match row {
            AliasRow::Managed(name) => {
                let Some(alias) = AliasBook::aliases(cx)
                    .iter()
                    .find(|alias| &alias.name == name)
                    .cloned()
                else {
                    return Vec::new();
                };
                let (play, edit, copy, remove) = (
                    alias.name.clone(),
                    alias.clone(),
                    alias.value.clone(),
                    alias.name,
                );
                vec![
                    MenuEntry::Action(self.menu_action(
                        cx.tr(Text::TypeInTerminal),
                        Icon::Play,
                        cx,
                        move |this, window, cx| this.play_alias(&play, window, cx),
                    )),
                    MenuEntry::Action(self.menu_action(
                        cx.tr(Text::Edit),
                        Icon::Pencil,
                        cx,
                        move |this, window, cx| {
                            this.open_alias_form(Some(edit.clone()), window, cx)
                        },
                    )),
                    MenuEntry::Action(self.menu_action(
                        cx.tr(Text::CopyCommand),
                        Icon::Copy,
                        cx,
                        move |this, _, cx| this.copy_alias_command(&copy, cx),
                    )),
                    MenuEntry::Separator,
                    MenuEntry::Action(self.menu_action(
                        cx.tr(Text::Delete),
                        Icon::Trash,
                        cx,
                        move |this, window, cx| {
                            this.ask_alias(AliasConfirm::Delete(remove.clone()), window, cx)
                        },
                    )),
                ]
            }
            AliasRow::Shell(name) => {
                let Some((_, value)) = self
                    .focused_shell_aliases(cx)
                    .into_iter()
                    .find(|(shell_name, _)| shell_name == name)
                else {
                    return Vec::new();
                };
                let play = name.clone();
                vec![
                    MenuEntry::Action(self.menu_action(
                        cx.tr(Text::TypeInTerminal),
                        Icon::Play,
                        cx,
                        move |this, window, cx| this.play_alias(&play, window, cx),
                    )),
                    MenuEntry::Action(self.menu_action(
                        cx.tr(Text::CopyCommand),
                        Icon::Copy,
                        cx,
                        move |this, _, cx| this.copy_alias_command(&value, cx),
                    )),
                ]
            }
        }
    }

    /// Renders the alias menu and confirmation over the window.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The overlays that are open.
    pub(super) fn render_alias_overlays(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some((row, position)) = self.aliases.row_menu.clone() {
            let entries = self.alias_entries(&row, cx);
            let entity = cx.entity().downgrade();
            overlays.push(
                PopoverMenu::new("alias-row-menu", entries, move |_, cx| {
                    entity
                        .update(cx, |this, cx| {
                            this.aliases.row_menu = None;
                            cx.notify();
                        })
                        .ok();
                })
                .at(position)
                .into_any_element(),
            );
        }
        if let Some(confirm) = self.aliases.confirm.clone() {
            overlays.push(self.render_alias_confirm(&confirm, cx));
        }
        overlays.extend(self.render_rc_dialog(cx));
        overlays
    }

    /// Renders an alias confirmation dialog.
    ///
    /// # Arguments
    /// * `confirm` - What would happen.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The dialog.
    fn render_alias_confirm(&self, confirm: &AliasConfirm, cx: &mut Context<Self>) -> AnyElement {
        let (title, body, accept) = match confirm {
            AliasConfirm::Delete(_) => {
                (Text::DeleteAliasTitle, Text::DeleteAliasBody, Text::Delete)
            }
            AliasConfirm::Discard => (Text::DiscardTitle, Text::DiscardBody, Text::Discard),
        };
        let entity = cx.entity().downgrade();
        Modal::new(
            "alias-confirm",
            cx.tr(title),
            cx.tr(body),
            move |window, cx| {
                entity
                    .update(cx, |this, cx| this.dismiss_alias_confirm(window, cx))
                    .ok();
            },
        )
        .focus(self.aliases.modal_focus.clone())
        .action(
            Button::new("alias-confirm-cancel", cx.tr(Text::Cancel))
                .variant(ButtonVariant::Secondary)
                .on_click(
                    cx.listener(|this, _, window, cx| this.dismiss_alias_confirm(window, cx)),
                ),
        )
        .action(
            Button::new("alias-confirm-accept", cx.tr(accept))
                .variant(ButtonVariant::Danger)
                .on_click(cx.listener(|this, _, window, cx| this.accept_alias_confirm(window, cx))),
        )
        .into_any_element()
    }

    /// Renders the banner of a failed write or an unreadable alias file.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The banner with Retry, or `None` when nothing failed.
    fn render_alias_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (title, detail, retry_write) = match (&self.aliases.failure, AliasBook::error(cx)) {
            (Some(failure), _) => (Text::AliasSaveFailed, failure.message.clone(), true),
            (None, Some(error)) if !self.aliases.editing() => {
                (Text::AliasReadFailed, error.message, false)
            }
            _ => return None,
        };
        let theme = cx.theme().clone();
        let banner = div()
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
                            .child(cx.tr(title)),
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
                    Button::new("alias-retry", cx.tr(Text::Retry))
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .disabled(self.aliases.saving)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if retry_write {
                                this.retry_alias_change(window, cx);
                            } else {
                                AliasBook::reload(cx);
                            }
                        })),
                ),
            );
        Some(banner.into_any_element())
    }

    /// Renders the Alias tab below the search field: banner, Rustle's aliases and the shell's.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The list, or the empty state when there is nothing to show.
    pub(super) fn render_aliases(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.history.query().trim().to_string();
        let managed = AliasBook::aliases(cx);
        let shell = self.focused_shell_aliases(cx);
        let retired = &self.aliases.retired;
        let unmanaged = shell_matches(&shell, &managed, retired, "").len();
        let banner = self.render_alias_banner(cx);
        if managed.is_empty() && unmanaged == 0 && query.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .children(banner)
                .child(self.render_empty_state(cx))
                .child(self.render_rc_footer(cx))
                .into_any_element();
        }
        let managed_rows: Vec<AnyElement> = managed_matches(&managed, &query)
            .into_iter()
            .enumerate()
            .map(|(index, alias)| self.render_alias_row(index, alias, cx))
            .collect();
        let shell_rows = shell_matches(&shell, &managed, &self.aliases.retired, &query);
        let open = shell_section_open(self.aliases.shell_open, unmanaged, !query.is_empty());
        let shell_elements: Vec<AnyElement> = if open {
            shell_rows
                .iter()
                .enumerate()
                .map(|(index, (name, value))| self.render_shell_row(index, name, value, cx))
                .collect()
        } else {
            Vec::new()
        };
        let nothing = managed_rows.is_empty() && shell_rows.is_empty();
        let theme = cx.theme().clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(banner)
            .child(
                div()
                    .id("alias-list")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S2))
                    .overflow_y_scroll()
                    .when(!managed_rows.is_empty(), |el| {
                        el.child(section(cx.tr(Text::RustleAliases), cx))
                    })
                    .children(managed_rows)
                    .when(!shell_rows.is_empty(), |el| {
                        el.child(self.render_shell_header(open, shell_rows.len(), cx))
                    })
                    .children(shell_elements)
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
            .child(self.render_rc_footer(cx))
            .into_any_element()
    }

    /// Renders a row of one of Rustle's aliases.
    ///
    /// # Arguments
    /// * `index` - The row's position, for element ids.
    /// * `alias` - The alias.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row, opening the form on click and the menu on a right click.
    fn render_alias_row(&self, index: usize, alias: &Alias, cx: &Context<Self>) -> AnyElement {
        let subtitle = alias
            .description
            .clone()
            .unwrap_or_else(|| alias.value.clone());
        let (edit, play, menu_row, menu_more) = (
            alias.clone(),
            alias.name.clone(),
            AliasRow::Managed(alias.name.clone()),
            AliasRow::Managed(alias.name.clone()),
        );
        let item = ListRow::new(("alias", index), alias.name.clone())
            .mono()
            .subtitle(subtitle)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_alias_form(Some(edit.clone()), window, cx)
            }))
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S2))
                    .child(
                        IconButton::new(
                            ("alias-play", index),
                            Icon::Play,
                            cx.tr(Text::TypeInTerminal),
                        )
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.play_alias(&play, window, cx);
                            },
                        )),
                    )
                    .child(
                        IconButton::new(
                            ("alias-more", index),
                            Icon::More,
                            cx.tr(Text::AliasOptions),
                        )
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_alias_menu(
                                    menu_more.clone(),
                                    window.mouse_position(),
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        div()
            .id(("alias-wrap", index))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_alias_menu(menu_row.clone(), event.position, cx)
                }),
            )
            .child(item)
            .into_any_element()
    }

    /// Renders the header of the shell's aliases, which folds the section.
    ///
    /// # Arguments
    /// * `open` - True while the section shows its rows.
    /// * `count` - How many rows it holds.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The clickable header.
    fn render_shell_header(&self, open: bool, count: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let chevron = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        div()
            .id("shell-aliases-toggle")
            .flex()
            .items_center()
            .gap(px(spacing::S4))
            .px(px(spacing::S12 + spacing::S6))
            .pt(px(spacing::S8))
            .pb(px(spacing::S2))
            .cursor_pointer()
            .text_size(px(font_size::SM))
            .font_weight(FontWeight(font_weight::SEMIBOLD))
            .text_color(theme.text.tertiary.hsla())
            .child(cx.tr(Text::ShellAliases))
            .child(format!("({count})"))
            .child(IconView::new(chevron, theme.text.tertiary.hsla()).size(12.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.aliases.shell_open = Some(!open);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Renders a read-only row of one of the shell's aliases.
    ///
    /// # Arguments
    /// * `index` - The row's position, for element ids.
    /// * `name` - The alias name.
    /// * `value` - Its command.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row, with play and copy.
    fn render_shell_row(
        &self,
        index: usize,
        name: &str,
        value: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (play, copy, menu_row) = (
            name.to_string(),
            value.to_string(),
            AliasRow::Shell(name.to_string()),
        );
        let item = ListRow::new(("shell-alias", index), name.to_string())
            .mono()
            .subtitle(value.to_string())
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S2))
                    .child(
                        IconButton::new(
                            ("shell-alias-play", index),
                            Icon::Play,
                            cx.tr(Text::TypeInTerminal),
                        )
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.play_alias(&play, window, cx);
                            },
                        )),
                    )
                    .child(
                        IconButton::new(
                            ("shell-alias-copy", index),
                            Icon::Copy,
                            cx.tr(Text::CopyCommand),
                        )
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.copy_alias_command(&copy, cx);
                        })),
                    ),
            );
        div()
            .id(("shell-alias-wrap", index))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_alias_menu(menu_row.clone(), event.position, cx)
                }),
            )
            .child(item)
            .into_any_element()
    }

    /// Renders the alias form that replaces the tab's header, search and list.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The form, or nothing when it is closed.
    pub(super) fn render_alias_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(notes) = self.shown_notes(cx) else {
            return div().into_any_element();
        };
        let can_save = self.form_notes(cx).is_some_and(|notes| notes.can_save());
        let banner = self.render_alias_banner(cx);
        let Some(form) = self.aliases.form.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let language = cx.language();
        let name = form.draft(cx).name;
        let message = |note: &Option<Note>| {
            note.as_ref()
                .map(|note| note_message(language, note, &name))
        };
        let editing = form.previous.clone();
        let title = if editing.is_some() {
            Text::EditAlias
        } else {
            Text::NewAlias
        };
        let saving = self.aliases.saving;
        div()
            .key_context(FORM_CONTEXT)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_action(
                cx.listener(|this, _: &SaveAlias, window, cx| this.save_alias_form(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CancelAlias, window, cx| this.cancel_alias_form(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextField, window, cx| this.move_field(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousField, window, cx| {
                    this.move_field(false, window, cx)
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S4))
                    .h(px(size::TAB_STRIP))
                    .pl(px(spacing::S8))
                    .pr(px(spacing::S8))
                    .child(
                        IconButton::new("alias-back", Icon::ChevronLeft, cx.tr(Text::Back))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_alias_form(window, cx)
                            })),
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
                    .id("alias-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S12))
                    .px(px(spacing::S12))
                    .pb(px(spacing::S12))
                    .child(
                        Field::new(cx.tr(Text::Name), form.name.clone())
                            .message(message(&notes.name)),
                    )
                    .child(
                        Field::new(cx.tr(Text::Command), form.command.clone())
                            .message(message(&notes.command)),
                    )
                    .child(
                        Field::new(cx.tr(Text::Description), form.description.clone())
                            .message(message(&notes.description)),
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
                    .child(div().when_some(editing, |el, alias| {
                        el.child(
                            Button::new("alias-delete", cx.tr(Text::Delete))
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Small)
                                .icon(Icon::Trash)
                                .disabled(saving)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ask_alias(
                                        AliasConfirm::Delete(alias.name.clone()),
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(spacing::S6))
                            .child(
                                Button::new("alias-cancel", cx.tr(Text::Cancel))
                                    .variant(ButtonVariant::Secondary)
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_alias_form(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("alias-save", cx.tr(Text::Save))
                                    .variant(ButtonVariant::Primary)
                                    .size(ButtonSize::Small)
                                    .disabled(!can_save || saving)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_alias_form(window, cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempHome(std::path::PathBuf);

    impl TempHome {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "rustle-alias-tab-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn alias(name: &str, value: &str, description: Option<&str>) -> Alias {
        Alias::new(name, value, description)
    }

    fn shell(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn name_errors_come_before_hints() {
        let managed = vec![alias("gs", "git status", None), alias("ll", "ls -la", None)];
        let reported = shell(&[("ll", "ls -la"), ("la", "ls -A")]);
        let note = |name: &str, previous: Option<&str>, command: bool| {
            name_note(name, previous, &managed, &reported, command)
        };
        assert_eq!(
            note("", None, false),
            Some(Note::Problem(Problem::EmptyName))
        );
        assert_eq!(
            note("a b", None, false),
            Some(Note::Problem(Problem::BadCharacter(' ')))
        );
        assert_eq!(
            note("-x", None, false),
            Some(Note::Problem(Problem::BadStart('-')))
        );
        assert_eq!(
            note("if", None, true),
            Some(Note::Problem(Problem::ReservedWord))
        );
        assert_eq!(
            note("gs", None, false),
            Some(Note::Problem(Problem::Duplicate))
        );
        assert_eq!(
            note("gs", Some("ll"), false),
            Some(Note::Problem(Problem::Duplicate))
        );
        assert_eq!(note("gs", Some("gs"), false), None);
        assert_eq!(note("la", None, true), Some(Note::ReplacesShellAlias));
        assert_eq!(note("ll", Some("ll"), true), Some(Note::HidesCommand));
        assert_eq!(note("ls", None, true), Some(Note::HidesCommand));
        assert_eq!(note("mine", None, false), None);
    }

    #[test]
    fn empty_errors_wait_until_the_field_was_used() {
        let empty = Some(Note::Problem(Problem::EmptyName));
        assert_eq!(visible_note(empty.clone(), false), None);
        assert_eq!(visible_note(empty.clone(), true), empty);
        let value = Some(Note::Problem(Problem::EmptyValue));
        assert_eq!(visible_note(value.clone(), false), None);
        let bad = Some(Note::Problem(Problem::BadCharacter('/')));
        assert_eq!(visible_note(bad.clone(), false), bad);
        assert_eq!(
            visible_note(Some(Note::HidesCommand), false),
            Some(Note::HidesCommand)
        );
    }

    #[test]
    fn hints_do_not_block_saving() {
        let notes = FormNotes {
            name: Some(Note::HidesCommand),
            command: None,
            description: None,
        };
        assert!(notes.can_save());
        let blocked = FormNotes {
            name: None,
            command: Some(Note::Problem(Problem::EmptyValue)),
            description: None,
        };
        assert!(!blocked.can_save());
    }

    #[test]
    fn every_problem_has_a_message_in_both_languages() {
        let problems = [
            Problem::EmptyName,
            Problem::NameTooLong,
            Problem::BadCharacter('/'),
            Problem::BadStart('%'),
            Problem::ReservedWord,
            Problem::Duplicate,
            Problem::EmptyValue,
            Problem::ValueTooLong,
            Problem::MultilineValue,
            Problem::DescriptionTooLong,
            Problem::MultilineDescription,
        ];
        for language in Language::ALL {
            for problem in &problems {
                assert!(!problem_text(language, problem).is_empty());
            }
        }
        assert!(problem_text(Language::En, &Problem::BadCharacter('/')).contains('/'));
        assert!(problem_text(Language::Es, &Problem::BadStart('%')).contains('%'));
        assert_ne!(
            problem_text(Language::En, &Problem::Duplicate),
            problem_text(Language::Es, &Problem::Duplicate)
        );
    }

    #[test]
    fn search_matches_name_command_and_description() {
        let managed = vec![
            alias("gs", "git status", Some("Show changes")),
            alias("dc", "docker compose", None),
        ];
        let names = |query: &str| {
            managed_matches(&managed, query)
                .into_iter()
                .map(|alias| alias.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["gs", "dc"]);
        assert_eq!(names("GS"), ["gs"]);
        assert_eq!(names("compose"), ["dc"]);
        assert_eq!(names("changes"), ["gs"]);
        assert!(names("nothing").is_empty());
    }

    #[test]
    fn shell_section_skips_managed_and_retired_aliases_and_sorts() {
        let managed = vec![alias("gs", "git status", None)];
        let retired = vec![alias("gd", "git diff", None), alias("ll", "ls -l", None)];
        let reported = shell(&[
            ("ll", "ls -la"),
            ("gs", "git status"),
            ("ga", "git add"),
            ("gd", "git diff"),
        ]);
        let names = |query: &str| {
            shell_matches(&reported, &managed, &retired, query)
                .into_iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["ga", "ll"]);
        assert_eq!(names("git"), ["ga"]);
        assert_eq!(names("LS"), ["ll"]);
    }

    #[test]
    fn shell_section_folds_when_long() {
        assert!(shell_section_open(None, 0, false));
        assert!(shell_section_open(None, SHELL_FOLD_AT, false));
        assert!(!shell_section_open(None, SHELL_FOLD_AT + 1, false));
        assert!(shell_section_open(None, SHELL_FOLD_AT + 1, true));
        assert!(shell_section_open(Some(true), 100, false));
        assert!(!shell_section_open(Some(false), 1, false));
    }

    #[test]
    fn play_types_the_name_and_a_space() {
        assert_eq!(play_text("gs"), "gs ");
    }

    #[test]
    fn changes_write_the_file_and_report_problems() {
        let home = TempHome::new();
        let saved = run_change(
            &Change::Save {
                previous: None,
                alias: alias("gs", "git status", Some("Show changes")),
            },
            home.path(),
        )
        .unwrap();
        assert_eq!(saved, vec![alias("gs", "git status", Some("Show changes"))]);
        let renamed = run_change(
            &Change::Save {
                previous: Some("gs".into()),
                alias: alias("gst", "git status -sb", None),
            },
            home.path(),
        )
        .unwrap();
        assert_eq!(renamed, vec![alias("gst", "git status -sb", None)]);
        let duplicate = run_change(
            &Change::Save {
                previous: None,
                alias: alias("gst", "git stash", None),
            },
            home.path(),
        );
        assert!(
            matches!(duplicate, Err(SaveError::Invalid(problems)) if problems == [Problem::Duplicate])
        );
        let deleted = run_change(&Change::Delete("gst".into()), home.path()).unwrap();
        assert!(deleted.is_empty());
    }

    fn plain_shell(program: &str, home: &Path, args: &[&str]) -> (String, String) {
        let output = std::process::Command::new(program)
            .args(args)
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .env("TERM", "dumb")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    #[test]
    fn exit_check_the_first_alias_offer_brings_the_alias_to_plain_zsh_and_bash_login_shells() {
        use super::super::rc::{apply_rc_changes, initial_choices, rc_changes, should_offer};
        use crate::aliases::read_rc;
        use rustle_alias::RcState;

        let home = TempHome::new();
        let root = home.path();
        let zshrc = "export KEEP=1\n";
        let profile = "[ -r ~/.bashrc ] && . ~/.bashrc\n";
        let bashrc = "export B=1\n";
        std::fs::create_dir_all(root.join("dotfiles")).unwrap();
        std::fs::write(root.join("dotfiles/zshrc"), zshrc).unwrap();
        std::os::unix::fs::symlink("dotfiles/zshrc", root.join(".zshrc")).unwrap();
        std::fs::write(root.join(".bash_profile"), profile).unwrap();
        std::fs::write(root.join(".bashrc"), bashrc).unwrap();

        let saved = run_change(
            &Change::Save {
                previous: None,
                alias: alias("rexit", "echo exit-ok 'it'\\''s'", Some("Exit check")),
            },
            root,
        )
        .unwrap();
        let entries = read_rc(&FileAliasFs, root, None, false);
        assert_eq!(entries.len(), 2);
        assert!(entries[1].target.path.ends_with(".bashrc"));
        assert!(should_offer(0, saved.len(), &entries));

        let choices = initial_choices(&entries, true);
        let errors = apply_rc_changes(&FileAliasFs, &rc_changes(&entries, &choices));
        assert!(errors.is_empty(), "{errors:?}");
        let installed = read_rc(&FileAliasFs, root, None, false);
        assert!(
            installed
                .iter()
                .all(|entry| entry.state() == Some(RcState::Installed))
        );
        assert!(!should_offer(1, 2, &installed));
        assert!(
            std::fs::symlink_metadata(root.join(".zshrc"))
                .unwrap()
                .file_type()
                .is_symlink()
        );

        let (out, err) = plain_shell("/bin/zsh", root, &["-i", "-c", "rexit; echo $KEEP"]);
        assert_eq!(out, "exit-ok it's\n1\n", "{err}");
        let (out, err) = plain_shell("/bin/bash", root, &["-l", "-i", "-c", "rexit"]);
        assert_eq!(out, "exit-ok it's\n", "{err}");

        let off = vec![false; installed.len()];
        let errors = apply_rc_changes(&FileAliasFs, &rc_changes(&installed, &off));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            std::fs::read_to_string(root.join("dotfiles/zshrc")).unwrap(),
            zshrc
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".bash_profile")).unwrap(),
            profile
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".bashrc")).unwrap(),
            bashrc
        );
        let (out, err) = plain_shell("/bin/zsh", root, &["-i", "-c", "rexit"]);
        assert_eq!(out, "");
        assert!(err.contains("rexit"), "{err}");
    }
}
