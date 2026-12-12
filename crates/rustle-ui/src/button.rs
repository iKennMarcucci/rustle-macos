use gpui::{
    App, BoxShadow, ClickEvent, ElementId, FontWeight, Hsla, IntoElement, ParentElement,
    RenderOnce, Role, SharedString, Styled, Window, div, point, prelude::*, px,
};
use rustle_core::color::Rgba;
use rustle_core::metrics::{font_size, font_weight, radius, size, spacing};
use rustle_core::theme::Theme;

use crate::icon::{Icon, IconView};
use crate::state::{ToHsla, UiExt, play_click};

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub trait PressKeepsFocus: InteractiveElement + Sized {
    /// Keeps a pointer press from moving keyboard focus, as native macOS controls do.
    ///
    /// # Returns
    /// The element, still focusable with Tab.
    fn press_keeps_focus(self) -> Self {
        self.on_any_mouse_down(|_, window, _| window.prevent_default())
    }
}

impl<E: InteractiveElement> PressKeepsFocus for E {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonSize {
    Small,
    Medium,
}

struct ButtonColors {
    fill: Hsla,
    text: Hsla,
    border: Option<Hsla>,
    hover: Hsla,
    press: Hsla,
}

impl ButtonColors {
    /// Resolves the colors of a button variant from the theme.
    ///
    /// # Arguments
    /// * `variant` - The button variant.
    /// * `theme` - The active theme.
    ///
    /// # Returns
    /// Fill, text, border, hover and press colors.
    fn of(variant: ButtonVariant, theme: &Theme) -> Self {
        let surface = theme.surface[1];
        match variant {
            ButtonVariant::Primary => Self {
                fill: theme.accent_fill.hsla(),
                text: theme.on_accent.hsla(),
                border: None,
                hover: theme.accent_fill.mix(theme.foreground, 0.12).hsla(),
                press: theme.accent_fill.mix(theme.foreground, 0.22).hsla(),
            },
            ButtonVariant::Secondary => Self {
                fill: surface.hsla(),
                text: theme.text.primary.hsla(),
                border: Some(theme.border.normal.hsla()),
                hover: theme.overlay.hover.over(surface).hsla(),
                press: theme.overlay.press.over(surface).hsla(),
            },
            ButtonVariant::Ghost => Self {
                fill: Rgba::BLACK.with_alpha(0.0).hsla(),
                text: theme.text.secondary.hsla(),
                border: None,
                hover: theme.overlay.hover.hsla(),
                press: theme.overlay.press.hsla(),
            },
            ButtonVariant::Danger => Self {
                fill: theme.status.error.with_alpha(0.14).hsla(),
                text: theme.status.error.hsla(),
                border: None,
                hover: theme.status.error.with_alpha(0.22).hsla(),
                press: theme.status.error.with_alpha(0.30).hsla(),
            },
        }
    }
}

/// Builds the focus ring drawn around keyboard-focused controls.
///
/// # Arguments
/// * `theme` - The active theme.
///
/// # Returns
/// A spread shadow in the focus ring color.
pub fn focus_ring(theme: &Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme.focus_ring.hsla(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(size::FOCUS_RING),
        inset: false,
    }]
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<Icon>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    /// Creates a secondary, medium button with a label.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `label` - The visible text.
    ///
    /// # Returns
    /// The button.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: Some(label.into()),
            icon: None,
            variant: ButtonVariant::Secondary,
            size: ButtonSize::Medium,
            disabled: false,
            on_click: None,
        }
    }

    /// Sets the leading icon.
    ///
    /// # Arguments
    /// * `icon` - The icon shown before the label.
    ///
    /// # Returns
    /// The button.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets the visual variant.
    ///
    /// # Arguments
    /// * `variant` - Primary, secondary, ghost or danger.
    ///
    /// # Returns
    /// The button.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Sets the size.
    ///
    /// # Arguments
    /// * `size` - Small or medium.
    ///
    /// # Returns
    /// The button.
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Enables or disables the button.
    ///
    /// # Arguments
    /// * `disabled` - True to ignore clicks and dim the button.
    ///
    /// # Returns
    /// The button.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets the click handler.
    ///
    /// # Arguments
    /// * `handler` - Called after the click sound on every activation.
    ///
    /// # Returns
    /// The button.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let colors = ButtonColors::of(self.variant, theme);
        let ring = focus_ring(theme);
        let (height, padding, text_size) = match self.size {
            ButtonSize::Small => (size::CONTROL_SM, spacing::S8, font_size::SM),
            ButtonSize::Medium => (size::CONTROL_MD, spacing::S12, font_size::BASE),
        };
        let label = self.label.clone();
        let (hover, press, disabled) = (colors.hover, colors.press, self.disabled);
        div()
            .id(self.id)
            .role(Role::Button)
            .when_some(label.clone(), |el, label| el.aria_label(label))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(spacing::S6))
            .h(px(height))
            .px(px(padding))
            .rounded(px(radius::CONTROL))
            .bg(colors.fill)
            .text_color(colors.text)
            .when_some(colors.border, |el, border| {
                el.border_1().border_color(border)
            })
            .text_size(px(text_size))
            .font_weight(FontWeight(font_weight::MEDIUM))
            .whitespace_nowrap()
            .when_some(self.icon, |el, icon| {
                el.child(IconView::new(icon, colors.text).size(14.0))
            })
            .when_some(label, |el, label| el.child(label))
            .when(disabled, |el| el.opacity(0.4))
            .when(!disabled, |el| {
                el.focusable()
                    .press_keeps_focus()
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(press))
                    .focus_visible(move |style| style.shadow(ring))
                    .when_some(self.on_click, |el, handler| {
                        el.on_click(move |event, window, cx| {
                            play_click(cx);
                            handler(event, window, cx);
                        })
                    })
            })
    }
}

#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    selected: bool,
    disabled: bool,
    size: ButtonSize,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    /// Creates a ghost icon button.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `icon` - The icon.
    /// * `label` - Accessible label, also shown as tooltip.
    ///
    /// # Returns
    /// The icon button.
    pub fn new(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            selected: false,
            disabled: false,
            size: ButtonSize::Medium,
            on_click: None,
        }
    }

    /// Dims the button and ignores clicks on it.
    ///
    /// # Arguments
    /// * `disabled` - True when the action cannot run now.
    ///
    /// # Returns
    /// The icon button.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks the button as selected.
    ///
    /// # Arguments
    /// * `selected` - True to show the selected state.
    ///
    /// # Returns
    /// The icon button.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Sets the size.
    ///
    /// # Arguments
    /// * `size` - Small (24 px) or medium (28 px).
    ///
    /// # Returns
    /// The icon button.
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Sets the click handler.
    ///
    /// # Arguments
    /// * `handler` - Called after the click sound.
    ///
    /// # Returns
    /// The icon button.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let side = match self.size {
            ButtonSize::Small => size::CONTROL_SM,
            ButtonSize::Medium => size::CONTROL_MD,
        };
        let color = if self.disabled {
            theme.text.disabled
        } else if self.selected {
            theme.text.primary
        } else {
            theme.text.secondary
        };
        let disabled = self.disabled;
        let (hover, press) = (theme.overlay.hover.hsla(), theme.overlay.press.hsla());
        let ring = focus_ring(theme);
        let label = self.label.clone();
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .rounded(px(radius::CONTROL))
            .when(self.selected, |el| el.bg(theme.overlay.selected.hsla()))
            .tooltip(move |_window, cx| crate::tooltip::Tooltip::view(label.clone(), None, cx))
            .child(IconView::new(self.icon, color.hsla()))
            .when(!disabled, |el| {
                el.focusable()
                    .press_keeps_focus()
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(press))
                    .focus_visible(move |style| style.shadow(ring))
                    .when_some(self.on_click, |el, handler| {
                        el.on_click(move |event, window, cx| {
                            play_click(cx);
                            handler(event, window, cx);
                        })
                    })
            })
    }
}
