use gpui::{
    App, Bounds, Context, FocusHandle, KeyBinding, Menu, MenuItem, TitlebarOptions, Window,
    WindowBounds, WindowOptions, actions, div, point, prelude::*, px, rgb, size,
};
use gpui_platform::application;

actions!(rustle, [Quit, CloseWindow]);

struct Workspace {
    focus_handle: FocusHandle,
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x0A0C0F))
            .text_color(rgb(0x1597C1))
            .text_xl()
            .child("Rustle")
    }
}

/// Builds the options of the main window.
///
/// # Arguments
/// * `cx` - Application context used to center the window on the active display.
///
/// # Returns
/// Window options with a transparent titlebar and an unthrottled inactive frame rate.
fn main_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1100.0), px(720.0)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Rustle".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(14.0))),
        }),
        window_min_size: Some(size(px(480.0), px(320.0))),
        inactive_frame_interval: None,
        ..Default::default()
    }
}

/// Registers global actions, key bindings and the application menu.
///
/// # Arguments
/// * `cx` - Application context receiving the registrations.
fn register_app_actions(cx: &mut App) {
    cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
    ]);
    cx.set_menus([Menu::new("Rustle").items([MenuItem::action("Quit Rustle", Quit)])]);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// Starts the application and opens the main window.
fn main() {
    application().run(|cx: &mut App| {
        register_app_actions(cx);
        cx.open_window(main_window_options(cx), |window, cx| {
            cx.new(|cx| {
                let focus_handle = cx.focus_handle();
                focus_handle.focus(window, cx);
                Workspace { focus_handle }
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
