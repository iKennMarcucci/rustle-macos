use gpui::{
    Animation, AnimationExt, AnyView, App, AppContext, Context, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::*, px,
};
use rustle_core::metrics::{CubicBezier, Motion, font_size, radius, spacing};

use crate::kbd::Kbd;
use crate::state::{ToHsla, UiExt};

pub struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    /// Creates a tooltip view for `.tooltip(...)` builders.
    ///
    /// # Arguments
    /// * `text` - The tooltip text.
    /// * `shortcut` - Optional keyboard shortcut shown as a key chip.
    /// * `cx` - Application context used to create the view.
    ///
    /// # Returns
    /// The tooltip as a type-erased view.
    pub fn view(text: SharedString, shortcut: Option<SharedString>, cx: &mut App) -> AnyView {
        cx.new(|_| Self { text, shortcut }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().pl(px(spacing::S8)).pt(px(spacing::S12)).child(
            div()
                .flex()
                .items_center()
                .gap(px(spacing::S8))
                .px(px(spacing::S8))
                .py(px(spacing::S4))
                .rounded(px(radius::CONTROL))
                .bg(theme.surface[3].hsla())
                .border_1()
                .border_color(theme.border.normal.hsla())
                .shadow_md()
                .text_size(px(font_size::SM))
                .text_color(theme.text.primary.hsla())
                .whitespace_nowrap()
                .child(self.text.clone())
                .when_some(self.shortcut.clone(), |el, keys| el.child(Kbd::new(keys)))
                .with_animation(
                    "tooltip-fade",
                    Animation::new(Motion::Medium.duration(false))
                        .with_easing(|t| CubicBezier::STANDARD.ease(t)),
                    |el, delta| el.opacity(delta),
                ),
        )
    }
}
