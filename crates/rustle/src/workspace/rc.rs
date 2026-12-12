use std::path::PathBuf;

use gpui::{
    AnyElement, ClipboardItem, Context, IntoElement, ParentElement, Styled, Window, div,
    prelude::*, px,
};
use rustle_alias::{AliasFs, RC_LINE, RcShell, RcState, RcStatus, offer_rc, set_rc};
use rustle_core::i18n::Text;
use rustle_core::metrics::{font_size, radius, spacing, terminal_font};
use rustle_pty::home_dir;
use rustle_store::FileAliasFs;
use rustle_ui::button::{Button, ButtonSize, ButtonVariant};
use rustle_ui::icon::Icon;
use rustle_ui::overlay::{Modal, ToastKind};
use rustle_ui::state::{ToHsla, UiExt};
use rustle_ui::switch::Switch;

use super::Workspace;
use crate::aliases::{RcEntry, bash_login, read_rc, user_zdotdir};
use crate::terminal::display_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RcDialog {
    choices: Vec<bool>,
    errors: Vec<(PathBuf, String)>,
    applying: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RcPanel {
    entries: Vec<RcEntry>,
    dialog: Option<RcDialog>,
}

impl RcPanel {
    /// Replaces the startup files' states with a fresh read.
    ///
    /// # Arguments
    /// * `entries` - The files and their states.
    pub(super) fn set_entries(&mut self, entries: Vec<RcEntry>) {
        self.entries = entries;
    }

    /// Returns the startup files as last read.
    ///
    /// # Returns
    /// The entries, zsh first.
    pub(super) fn entries(&self) -> &[RcEntry] {
        &self.entries
    }
}

/// Reads the user's startup files with the user's own `ZDOTDIR` and login shell.
///
/// # Returns
/// One entry per file to offer.
pub(super) fn read_user_rc() -> Vec<RcEntry> {
    read_rc(
        &FileAliasFs,
        &home_dir(),
        user_zdotdir().as_deref(),
        bash_login(),
    )
}

/// Summarizes the startup files for the tab footer.
///
/// # Arguments
/// * `entries` - The files and their states.
///
/// # Returns
/// Text such as `zsh ✓ · bash —`, with `!` for a file that could not be read.
pub(super) fn rc_summary(entries: &[RcEntry]) -> String {
    entries
        .iter()
        .map(|entry| {
            let mark = match entry.state() {
                Some(RcState::Installed | RcState::Manual) => "✓",
                Some(RcState::Absent | RcState::Missing) => "—",
                None => "!",
            };
            format!("{} {mark}", shell_name(entry.target.shell))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Picks the switch positions the dialog opens with.
///
/// # Arguments
/// * `entries` - The files and their states.
/// * `offer` - True when the dialog offers the line after the first alias.
///
/// # Returns
/// On for files that load the aliases, and for every other readable file when offering.
pub(super) fn initial_choices(entries: &[RcEntry], offer: bool) -> Vec<bool> {
    entries
        .iter()
        .map(|entry| match entry.state() {
            Some(RcState::Installed | RcState::Manual) => true,
            Some(RcState::Absent | RcState::Missing) => offer,
            None => false,
        })
        .collect()
}

/// Lists the writes Apply makes: the line added where switched on, removed where switched off.
///
/// # Arguments
/// * `entries` - The files and their states.
/// * `choices` - The switch positions.
///
/// # Returns
/// Each file to change and whether the line goes in; lines of the user's own are never touched.
pub(super) fn rc_changes(entries: &[RcEntry], choices: &[bool]) -> Vec<(PathBuf, bool)> {
    entries
        .iter()
        .zip(choices)
        .filter_map(|(entry, on)| match entry.state()? {
            RcState::Manual => None,
            RcState::Installed => (!on).then(|| (entry.target.path.clone(), false)),
            RcState::Absent | RcState::Missing => on.then(|| (entry.target.path.clone(), true)),
        })
        .collect()
}

/// Tells whether a save should offer the line: the first alias, and no file loads them yet.
///
/// # Arguments
/// * `before` - How many aliases there were.
/// * `after` - How many there are now.
/// * `entries` - The startup files and their states.
///
/// # Returns
/// True to open the dialog.
pub(super) fn should_offer(before: usize, after: usize, entries: &[RcEntry]) -> bool {
    let statuses: Vec<RcStatus> = entries
        .iter()
        .filter_map(|entry| entry.status.clone().ok())
        .collect();
    offer_rc(before, after, &statuses)
}

/// Returns the shell's name as the user types it.
///
/// # Arguments
/// * `shell` - The shell.
///
/// # Returns
/// `zsh` or `bash`.
fn shell_name(shell: RcShell) -> &'static str {
    match shell {
        RcShell::Zsh => "zsh",
        RcShell::Bash => "bash",
    }
}

/// Names a startup file the way the dialog shows it.
///
/// # Arguments
/// * `entry` - The file.
/// * `home` - The home folder.
///
/// # Returns
/// The shell and the path under `~`, with the real file after an arrow when it is a link.
pub(super) fn rc_label(entry: &RcEntry, home: &str) -> String {
    let path = display_path(&entry.target.path.to_string_lossy(), home);
    let real = entry
        .status
        .as_ref()
        .ok()
        .map(|status| status.real.clone())
        .filter(|real| *real != entry.target.path)
        .map(|real| display_path(&real.to_string_lossy(), home));
    match real {
        Some(real) => format!("{} · {path} → {real}", shell_name(entry.target.shell)),
        None => format!("{} · {path}", shell_name(entry.target.shell)),
    }
}

/// Adds or removes Rustle's line in each file.
///
/// # Arguments
/// * `fs` - The file system.
/// * `changes` - The files to change and whether the line goes in.
///
/// # Returns
/// The files that could not be changed, with the reason.
pub(super) fn apply_rc_changes(
    fs: &dyn AliasFs,
    changes: &[(PathBuf, bool)],
) -> Vec<(PathBuf, String)> {
    changes
        .iter()
        .filter_map(|(path, on)| {
            set_rc(fs, path, *on)
                .err()
                .map(|error| (path.clone(), error.message))
        })
        .collect()
}

/// Writes every change to the user's files, then reads them again.
///
/// # Arguments
/// * `changes` - The files to change and whether the line goes in.
///
/// # Returns
/// The files that could not be changed with the reason, and the fresh states.
fn run_rc_changes(changes: &[(PathBuf, bool)]) -> (Vec<(PathBuf, String)>, Vec<RcEntry>) {
    (apply_rc_changes(&FileAliasFs, changes), read_user_rc())
}

impl Workspace {
    /// Rereads the startup files off the main thread, leaving an open dialog's files alone.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    pub(super) fn refresh_rc(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let entries = cx
                .background_executor()
                .spawn(async { read_user_rc() })
                .await;
            this.update(cx, |this, cx| {
                if this.aliases.rc().dialog.is_none() {
                    this.aliases.rc_mut().set_entries(entries);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Reads the startup files again, then opens the dialog on what they hold now.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn set_up_rc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let entries = cx
                .background_executor()
                .spawn(async { read_user_rc() })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.aliases.rc_mut().set_entries(entries);
                this.open_rc_dialog(false, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Opens the startup-file dialog.
    ///
    /// # Arguments
    /// * `offer` - True after the first alias, which switches every readable file on.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn open_rc_dialog(
        &mut self,
        offer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = initial_choices(self.aliases.rc().entries(), offer);
        self.aliases.rc_mut().dialog = Some(RcDialog {
            choices,
            errors: Vec::new(),
            applying: false,
        });
        self.aliases.focus_modal(window, cx);
        cx.notify();
    }

    /// Closes the startup-file dialog, unless it is still writing.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_rc_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rc = self.aliases.rc_mut();
        if rc.dialog.as_ref().is_some_and(|dialog| dialog.applying) {
            return;
        }
        rc.dialog = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Flips one switch of the dialog.
    ///
    /// # Arguments
    /// * `index` - The file's position.
    /// * `on` - The new position.
    /// * `cx` - The view's context.
    fn set_rc_choice(&mut self, index: usize, on: bool, cx: &mut Context<Self>) {
        if let Some(choice) = self
            .aliases
            .rc_mut()
            .dialog
            .as_mut()
            .and_then(|dialog| dialog.choices.get_mut(index))
        {
            *choice = on;
            cx.notify();
        }
    }

    /// Writes the dialog's choices, closing it when every file changed.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn apply_rc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.aliases.rc().dialog.as_ref() else {
            return;
        };
        if dialog.applying {
            return;
        }
        let changes = rc_changes(self.aliases.rc().entries(), &dialog.choices);
        if changes.is_empty() {
            self.close_rc_dialog(window, cx);
            return;
        }
        if let Some(dialog) = self.aliases.rc_mut().dialog.as_mut() {
            dialog.applying = true;
            dialog.errors.clear();
        }
        cx.spawn_in(window, async move |this, cx| {
            let (errors, entries) = cx
                .background_executor()
                .spawn(async move { run_rc_changes(&changes) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.rc_applied(errors, entries, window, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Shows what Apply did: closes the dialog, or keeps it open with each file's error.
    ///
    /// # Arguments
    /// * `errors` - The files that could not be changed.
    /// * `entries` - The fresh states.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn rc_applied(
        &mut self,
        errors: Vec<(PathBuf, String)>,
        entries: Vec<RcEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rc = self.aliases.rc_mut();
        rc.set_entries(entries);
        if let Some(dialog) = rc.dialog.as_mut() {
            dialog.applying = false;
        }
        if errors.is_empty() {
            self.close_rc_dialog(window, cx);
            let message = cx.tr(Text::RcUpdated);
            self.toasts.update(cx, |toasts, cx| {
                toasts.push(ToastKind::Success, message, cx)
            });
            return;
        }
        if let Some(dialog) = self.aliases.rc_mut().dialog.as_mut() {
            dialog.errors = errors;
        }
        cx.notify();
    }

    /// Copies Rustle's line so the user can paste it by hand.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn copy_rc_line(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(RC_LINE.to_string()));
        let message = cx.tr(Text::Copied);
        self.toasts.update(cx, |toasts, cx| {
            toasts.push(ToastKind::Success, message, cx)
        });
    }

    /// Renders the footer with the startup files' states and the Set up button.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The footer.
    pub(super) fn render_rc_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let summary = rc_summary(self.aliases.rc().entries());
        let label = if summary.is_empty() {
            cx.tr(Text::OtherTerminals).to_string()
        } else {
            format!("{}: {summary}", cx.tr(Text::OtherTerminals))
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(spacing::S8))
            .px(px(spacing::S12 + spacing::S6))
            .py(px(spacing::S8))
            .border_t_1()
            .border_color(theme.border.subtle.hsla())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(font_size::SM))
                    .text_color(theme.text.tertiary.hsla())
                    .child(label),
            )
            .child(
                Button::new("rc-set-up", cx.tr(Text::SetUp))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(|this, _, window, cx| this.set_up_rc(window, cx))),
            )
            .into_any_element()
    }

    /// Renders the startup-file dialog when it is open.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The dialog, or `None`.
    pub(super) fn render_rc_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.aliases.rc().dialog.clone()?;
        let theme = cx.theme().clone();
        let home = home_dir().to_string_lossy().into_owned();
        let entity = cx.entity().downgrade();
        let rows: Vec<AnyElement> = self
            .aliases
            .rc()
            .entries()
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let on = dialog.choices.get(index).copied().unwrap_or(false);
                let state = entry.state();
                let failure = match &entry.status {
                    Err(error) => Some(error.message.clone()),
                    Ok(_) => dialog
                        .errors
                        .iter()
                        .find(|(path, _)| *path == entry.target.path)
                        .map(|(_, message)| message.clone()),
                };
                let note = match state {
                    Some(RcState::Manual) => Some(cx.tr(Text::RcAddedByYou)),
                    Some(RcState::Missing) if on => Some(cx.tr(Text::RcCreatesFile)),
                    _ => None,
                };
                let entity = entity.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S4))
                    .child(
                        Switch::new(("rc-switch", index), on)
                            .label(rc_label(entry, &home))
                            .disabled(
                                dialog.applying || matches!(state, None | Some(RcState::Manual)),
                            )
                            .on_toggle(move |on, _, cx| {
                                let on = *on;
                                entity
                                    .update(cx, |this, cx| this.set_rc_choice(index, on, cx))
                                    .ok();
                            }),
                    )
                    .when_some(note, |el, note| {
                        el.child(
                            div()
                                .text_size(px(font_size::SM))
                                .text_color(theme.text.tertiary.hsla())
                                .child(note),
                        )
                    })
                    .when_some(failure, |el, message| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(spacing::S4))
                                .child(
                                    div()
                                        .text_size(px(font_size::SM))
                                        .text_color(theme.status.error.hsla())
                                        .child(cx.tr(Text::RcEditFailed)),
                                )
                                .child(
                                    div()
                                        .text_size(px(font_size::XS))
                                        .text_color(theme.text.secondary.hsla())
                                        .child(message),
                                )
                                .child(
                                    div().flex().child(
                                        Button::new(("rc-copy-line", index), cx.tr(Text::CopyLine))
                                            .variant(ButtonVariant::Secondary)
                                            .size(ButtonSize::Small)
                                            .icon(Icon::Copy)
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.copy_rc_line(cx)),
                                            ),
                                    ),
                                ),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(spacing::S12))
            .child(
                div()
                    .p(px(spacing::S8))
                    .rounded(px(radius::CONTROL))
                    .bg(theme.surface[1].hsla())
                    .border_1()
                    .border_color(theme.border.subtle.hsla())
                    .font_family(terminal_font::FAMILY)
                    .text_size(px(font_size::XS))
                    .text_color(theme.text.primary.hsla())
                    .child(RC_LINE),
            )
            .children(rows);
        let dismiss = cx.entity().downgrade();
        Some(
            Modal::new(
                "rc-dialog",
                cx.tr(Text::RcTitle),
                cx.tr(Text::RcBody),
                move |window, cx| {
                    dismiss
                        .update(cx, |this, cx| this.close_rc_dialog(window, cx))
                        .ok();
                },
            )
            .focus(self.aliases.modal_focus())
            .content(content)
            .action(
                Button::new("rc-not-now", cx.tr(Text::NotNow))
                    .variant(ButtonVariant::Secondary)
                    .disabled(dialog.applying)
                    .on_click(cx.listener(|this, _, window, cx| this.close_rc_dialog(window, cx))),
            )
            .action(
                Button::new("rc-apply", cx.tr(Text::Apply))
                    .variant(ButtonVariant::Primary)
                    .disabled(dialog.applying)
                    .on_click(cx.listener(|this, _, window, cx| this.apply_rc(window, cx))),
            )
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rustle_alias::{FsError, FsErrorKind, RcTarget};

    use super::*;

    fn entry(shell: RcShell, path: &str, state: Option<RcState>) -> RcEntry {
        let target = RcTarget {
            shell,
            path: PathBuf::from(path),
        };
        let status = match state {
            Some(state) => Ok(RcStatus {
                target: target.clone(),
                real: PathBuf::from(path),
                state,
            }),
            None => Err(FsError {
                path: PathBuf::from(path),
                kind: FsErrorKind::Denied,
                message: "denied".into(),
            }),
        };
        RcEntry { target, status }
    }

    #[test]
    fn the_footer_marks_each_file() {
        let entries = vec![
            entry(RcShell::Zsh, "/h/.zshrc", Some(RcState::Installed)),
            entry(RcShell::Bash, "/h/.bash_profile", Some(RcState::Missing)),
        ];
        assert_eq!(rc_summary(&entries), "zsh ✓ · bash —");
        let manual = vec![entry(RcShell::Zsh, "/h/.zshrc", Some(RcState::Manual))];
        assert_eq!(rc_summary(&manual), "zsh ✓");
        let broken = vec![entry(RcShell::Zsh, "/h/.zshrc", None)];
        assert_eq!(rc_summary(&broken), "zsh !");
        assert_eq!(rc_summary(&[]), "");
    }

    #[test]
    fn the_offer_switches_readable_files_on_and_set_up_shows_the_current_state() {
        let entries = vec![
            entry(RcShell::Zsh, "/h/.zshrc", Some(RcState::Absent)),
            entry(RcShell::Bash, "/h/.bashrc", Some(RcState::Installed)),
            entry(RcShell::Bash, "/h/.profile", Some(RcState::Manual)),
            entry(RcShell::Bash, "/h/.bash_login", None),
        ];
        assert_eq!(initial_choices(&entries, true), [true, true, true, false]);
        assert_eq!(initial_choices(&entries, false), [false, true, true, false]);
    }

    #[test]
    fn apply_adds_and_removes_only_what_changed() {
        let entries = vec![
            entry(RcShell::Zsh, "/h/.zshrc", Some(RcState::Absent)),
            entry(RcShell::Bash, "/h/.bashrc", Some(RcState::Installed)),
            entry(RcShell::Bash, "/h/.profile", Some(RcState::Manual)),
            entry(RcShell::Bash, "/h/.bash_login", None),
        ];
        assert_eq!(
            rc_changes(&entries, &[true, false, false, true]),
            vec![
                (PathBuf::from("/h/.zshrc"), true),
                (PathBuf::from("/h/.bashrc"), false)
            ]
        );
        assert!(rc_changes(&entries, &[false, true, true, false]).is_empty());
    }

    #[test]
    fn the_offer_needs_the_first_alias_and_no_file_loading_them() {
        let absent = vec![entry(RcShell::Zsh, "/h/.zshrc", Some(RcState::Absent))];
        assert!(should_offer(0, 1, &absent));
        assert!(!should_offer(1, 2, &absent));
        assert!(!should_offer(0, 0, &absent));
        let manual = vec![entry(RcShell::Zsh, "/h/.zshrc", Some(RcState::Manual))];
        assert!(!should_offer(0, 1, &manual));
        let unreadable = vec![entry(RcShell::Zsh, "/h/.zshrc", None)];
        assert!(should_offer(0, 1, &unreadable));
    }

    #[test]
    fn labels_shorten_the_home_and_show_where_a_link_points() {
        let plain = entry(RcShell::Zsh, "/Users/a/.zshrc", Some(RcState::Absent));
        assert_eq!(rc_label(&plain, "/Users/a"), "zsh · ~/.zshrc");
        let mut linked = plain.clone();
        if let Ok(status) = linked.status.as_mut() {
            status.real = Path::new("/Users/a/dotfiles/zshrc").to_path_buf();
        }
        assert_eq!(
            rc_label(&linked, "/Users/a"),
            "zsh · ~/.zshrc → ~/dotfiles/zshrc"
        );
    }
}
