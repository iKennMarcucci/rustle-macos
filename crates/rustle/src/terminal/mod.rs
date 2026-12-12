mod blocks;
mod command;
mod completion;
mod element;
mod generators;
mod glyphs;
mod input;
mod keys;
mod metrics;
mod pane;
mod paths;
mod shell;
mod wake;

use gpui::{App, Global, KeyBinding, actions};
use rustle_core::metrics::terminal_font;
use rustle_ui::input as text_input;

pub(crate) use blocks::{display_path, format_duration};
pub(crate) use pane::{LOCALE_VARIABLES, REMOVED_ENV, default_locale, palette};
pub use pane::{PaneEvent, PaneStatus, TerminalPane};
pub use shell::{state_root, state_root_in};

const MIN_FONT_SIZE: f32 = 8.0;
const MAX_FONT_SIZE: f32 = 32.0;
const FONT_STEP: f32 = 1.0;

actions!(
    terminal,
    [
        ClearBuffer,
        ScrollPageUp,
        ScrollPageDown,
        ScrollToTop,
        ScrollToBottom,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        ToggleFrameStats,
    ]
);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerminalSettings {
    pub font_size: f32,
    pub show_stats: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_size: terminal_font::SIZE,
            show_stats: false,
        }
    }
}

impl Global for TerminalSettings {}

impl TerminalSettings {
    /// Reads the terminal settings.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The current settings, or the defaults before they are installed.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// Changes the settings and lets every pane observe the change.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `change` - Edits the settings.
    fn update(cx: &mut App, change: impl FnOnce(&mut Self)) {
        let mut settings = Self::get(cx);
        change(&mut settings);
        cx.set_global(settings);
    }
}

/// Installs terminal settings, global actions and key bindings.
///
/// # Arguments
/// * `cx` - Application context.
pub fn init(cx: &mut App) {
    cx.set_global(TerminalSettings::default());
    cx.on_action(|_: &ZoomIn, cx: &mut App| {
        TerminalSettings::update(cx, |settings| {
            settings.font_size = (settings.font_size + FONT_STEP).min(MAX_FONT_SIZE);
        })
    });
    cx.on_action(|_: &ZoomOut, cx: &mut App| {
        TerminalSettings::update(cx, |settings| {
            settings.font_size = (settings.font_size - FONT_STEP).max(MIN_FONT_SIZE);
        })
    });
    cx.on_action(|_: &ResetZoom, cx: &mut App| {
        TerminalSettings::update(cx, |settings| settings.font_size = terminal_font::SIZE)
    });
    cx.on_action(|_: &ToggleFrameStats, cx: &mut App| {
        TerminalSettings::update(cx, |settings| settings.show_stats = !settings.show_stats)
    });
    let context = Some("Terminal");
    cx.bind_keys([
        KeyBinding::new("cmd-c", text_input::Copy, context),
        KeyBinding::new("cmd-v", text_input::Paste, context),
        KeyBinding::new("cmd-a", text_input::SelectAll, context),
        KeyBinding::new("cmd-x", text_input::Cut, context),
        KeyBinding::new("cmd-z", text_input::Undo, context),
        KeyBinding::new("cmd-shift-z", text_input::Redo, context),
        KeyBinding::new("cmd-k", ClearBuffer, context),
        KeyBinding::new("shift-pageup", ScrollPageUp, context),
        KeyBinding::new("shift-pagedown", ScrollPageDown, context),
        KeyBinding::new("shift-home", ScrollToTop, context),
        KeyBinding::new("shift-end", ScrollToBottom, context),
        KeyBinding::new("cmd-home", ScrollToTop, context),
        KeyBinding::new("cmd-end", ScrollToBottom, context),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ResetZoom, None),
        KeyBinding::new("alt-cmd-f", ToggleFrameStats, None),
    ]);
}
