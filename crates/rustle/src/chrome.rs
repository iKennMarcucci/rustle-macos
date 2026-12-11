use gpui::{Div, MouseButton, Pixels, Point, Stateful, div, point, prelude::*, px};

pub const TITLEBAR_HEIGHT: f32 = 38.0;
pub const TRAFFIC_LIGHTS_WIDTH: f32 = 84.0;

/// Places the traffic lights so they share the custom titlebar's vertical center.
///
/// # Returns
/// The traffic light origin for `TitlebarOptions`.
pub fn traffic_light_position() -> Point<Pixels> {
    point(px(14.0), px(12.0))
}

/// Creates an empty area of the custom titlebar that drags the window.
///
/// # Arguments
/// * `id` - Stable element id.
///
/// # Returns
/// A flexible spacer that moves the window on drag and zooms it on double-click.
pub fn drag_area(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .h_full()
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count >= 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        })
}
