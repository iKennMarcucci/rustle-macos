#![forbid(unsafe_code)]

pub mod button;
pub mod field;
pub mod icon;
pub mod input;
pub mod kbd;
pub mod layout;
pub mod line_edit;
pub mod list;
pub mod overlay;
pub mod state;
pub mod switch;
pub mod tooltip;

use gpui::App;
use rustle_core::theme::Appearance;

/// Installs the UI state and the component key bindings.
///
/// # Arguments
/// * `cx` - Application context.
/// * `config` - Preferences, adapters and initial modes.
/// * `system_appearance` - The appearance macOS reports at launch.
pub fn init(cx: &mut App, config: state::UiConfig, system_appearance: Appearance) {
    state::install(cx, config, system_appearance);
    input::bind_input_keys(cx);
}
