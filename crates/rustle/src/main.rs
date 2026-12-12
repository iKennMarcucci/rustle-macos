mod actions;
mod aliases;
mod chrome;
mod fonts;
mod gallery;
mod jobs;
mod purge;
mod recorder;
mod terminal;
mod workspace;

use gpui::{
    App, AppContext, Bounds, DisplayId, TitlebarOptions, WindowBounds, WindowOptions, prelude::*,
    px, size,
};
use gpui_platform::application;
use rustle_core::i18n::LanguagePreference;
use rustle_core::ports::{SystemPreferences, UiSoundPlayer};
use rustle_core::sound::click_wav;
use rustle_core::theme::ThemeMode;
use rustle_macos::{MacClickPlayer, MacSystemPreferences};
use rustle_ui::state::{UiConfig, appearance_of};

use crate::jobs::center::JobCenter;
use crate::recorder::Recorder;
use crate::terminal::state_root;
use crate::workspace::Workspace;

pub const NO_ACTIVATE_VARIABLE: &str = "RUSTLE_NO_ACTIVATE";
pub const DISPLAY_VARIABLE: &str = "RUSTLE_DISPLAY";

/// Builds the options of the main window.
///
/// # Arguments
/// * `cx` - Application context used to center the window on the active display.
/// * `focus` - Whether the window becomes key when shown.
///
/// # Returns
/// Window options with a transparent titlebar and an unthrottled inactive frame rate.
fn main_window_options(cx: &App, focus: bool) -> WindowOptions {
    let display = chosen_display(cx);
    WindowOptions {
        focus,
        display_id: display,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display,
            size(px(1100.0), px(720.0)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Rustle".into()),
            appears_transparent: true,
            traffic_light_position: Some(chrome::traffic_light_position()),
        }),
        window_min_size: Some(size(px(560.0), px(360.0))),
        inactive_frame_interval: None,
        ..Default::default()
    }
}

/// Builds the UI configuration from the macOS adapters.
///
/// # Returns
/// Defaults that follow the system, with the synthesized click loaded.
fn ui_config() -> UiConfig {
    let player =
        MacClickPlayer::new(&click_wav()).map(|player| Box::new(player) as Box<dyn UiSoundPlayer>);
    UiConfig {
        theme_mode: ThemeMode::System,
        language_preference: LanguagePreference::System,
        click_muted: false,
        preferences: Box::new(MacSystemPreferences),
        player,
    }
}

/// Finds the display live tests ask for with `RUSTLE_DISPLAY=<index>`, counted from 0 in the system's order.
///
/// # Arguments
/// * `cx` - Application context.
///
/// # Returns
/// The display, or `None` for the primary one.
fn chosen_display(cx: &App) -> Option<DisplayId> {
    let index: usize = std::env::var(DISPLAY_VARIABLE).ok()?.trim().parse().ok()?;
    cx.displays().get(index).map(|display| display.id())
}

/// Tells whether Rustle must start behind the other apps, as live tests ask with `RUSTLE_NO_ACTIVATE=1`.
///
/// # Returns
/// True when the variable is `1`.
fn starts_in_background() -> bool {
    std::env::var_os(NO_ACTIVATE_VARIABLE).is_some_and(|value| value == "1")
}

/// Starts the application and opens the main window.
fn main() {
    if std::env::args().skip(1).any(|arg| arg == purge::FLAG) {
        std::process::exit(purge::run_cli());
    }
    if std::env::args().nth(1).as_deref() == Some(jobs::environment::PRINT_ENV_FLAG) {
        std::process::exit(jobs::environment::print_env());
    }
    application().run(|cx: &mut App| {
        cx.set_reduce_motion(MacSystemPreferences.reduce_motion());
        let appearance = appearance_of(cx.window_appearance());
        rustle_ui::init(cx, ui_config(), appearance);
        fonts::register(cx).ok();
        terminal::init(cx);
        aliases::init(cx);
        actions::register(cx);
        workspace::bind_keys(cx);
        let (recorder, opened) = Recorder::start(state_root());
        cx.set_global(recorder);
        cx.on_app_quit(|cx| {
            JobCenter::note_quit(cx);
            let flushed = cx.global::<Recorder>().query(|_| ());
            async move {
                flushed.await.ok();
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let background = starts_in_background();
        cx.open_window(main_window_options(cx, !background), |window, cx| {
            cx.new(|cx| Workspace::new(window, cx, opened))
        })
        .detach_and_log_err(cx);
        if !background {
            cx.activate(true);
        }
    });
}
