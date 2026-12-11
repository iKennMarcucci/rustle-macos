use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px};
use rustle_core::metrics::{font_size, radius, spacing};

use crate::state::{ToHsla, UiExt};

#[derive(IntoElement)]
pub struct Kbd {
    keys: SharedString,
}

impl Kbd {
    /// Creates a key chip such as `⌘1`.
    ///
    /// # Arguments
    /// * `keys` - The rendered key combination.
    ///
    /// # Returns
    /// The chip.
    pub fn new(keys: impl Into<SharedString>) -> Self {
        Self { keys: keys.into() }
    }
}

impl RenderOnce for Kbd {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex_none()
            .px(px(spacing::S4))
            .py(px(1.0))
            .rounded(px(radius::CHIP))
            .bg(theme.surface[2].hsla())
            .border_1()
            .border_color(theme.border.subtle.hsla())
            .text_size(px(font_size::XS))
            .text_color(theme.text.secondary.hsla())
            .child(self.keys)
    }
}
