use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    prelude::*, px,
};
use rustle_core::metrics::{font_size, spacing};

use crate::state::{ToHsla, UiExt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldMessage {
    Error(SharedString),
    Hint(SharedString),
}

#[derive(IntoElement)]
pub struct Field {
    label: SharedString,
    input: AnyElement,
    message: Option<FieldMessage>,
}

impl Field {
    /// Creates a labelled form field.
    ///
    /// # Arguments
    /// * `label` - The text above the input.
    /// * `input` - The input element.
    ///
    /// # Returns
    /// The field, with no message.
    pub fn new(label: impl Into<SharedString>, input: impl IntoElement) -> Self {
        Self {
            label: label.into(),
            input: input.into_any_element(),
            message: None,
        }
    }

    /// Sets the line shown under the input.
    ///
    /// # Arguments
    /// * `message` - An error, a hint, or nothing.
    ///
    /// # Returns
    /// The field.
    pub fn message(mut self, message: Option<FieldMessage>) -> Self {
        self.message = message;
        self
    }
}

impl RenderOnce for Field {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (text, color) = match self.message {
            Some(FieldMessage::Error(text)) => (Some(text), theme.status.error),
            Some(FieldMessage::Hint(text)) => (Some(text), theme.text.tertiary),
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
                    .child(self.label),
            )
            .child(self.input)
            .when_some(text, |el, text| {
                el.child(
                    div()
                        .text_size(px(font_size::SM))
                        .text_color(color.hsla())
                        .child(text),
                )
            })
    }
}
