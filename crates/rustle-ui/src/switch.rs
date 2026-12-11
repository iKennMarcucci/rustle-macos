use crate::button::PressKeepsFocus;
use std::rc::Rc;

use gpui::{
    Animation, AnimationExt, App, ElementId, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, Styled, Toggled, Window, div, prelude::*, px,
};
use rustle_core::metrics::{CubicBezier, Motion, font_size, spacing};

use crate::button::focus_ring;
use crate::state::{ToHsla, UiExt, play_click};

pub type ToggleHandler = Rc<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

const TRACK_WIDTH: f32 = 28.0;
const TRACK_HEIGHT: f32 = 16.0;
const KNOB: f32 = 12.0;
const KNOB_INSET: f32 = 2.0;

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    disabled: bool,
    on_toggle: Option<ToggleHandler>,
}

impl Switch {
    /// Creates a switch.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `checked` - Current state.
    ///
    /// # Returns
    /// The switch.
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            disabled: false,
            on_toggle: None,
        }
    }

    /// Adds a label to the right of the track.
    ///
    /// # Arguments
    /// * `label` - The label text, also used for accessibility.
    ///
    /// # Returns
    /// The switch.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Enables or disables the switch.
    ///
    /// # Arguments
    /// * `disabled` - True to ignore clicks and dim the switch.
    ///
    /// # Returns
    /// The switch.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets the handler receiving the new state.
    ///
    /// # Arguments
    /// * `handler` - Called with the toggled value.
    ///
    /// # Returns
    /// The switch.
    pub fn on_toggle(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let checked = self.checked;
        let track = if checked {
            theme.accent_fill
        } else {
            theme.surface[3]
        };
        let knob = if checked {
            theme.on_accent
        } else {
            theme.text.secondary.over(theme.surface[3])
        };
        let ring = focus_ring(theme);
        let travel = TRACK_WIDTH - KNOB - 2.0 * KNOB_INSET;
        let (from, to) = if checked {
            (0.0, travel)
        } else {
            (travel, 0.0)
        };
        let text_color = theme.text.primary.hsla();
        div()
            .id(self.id.clone())
            .role(Role::Switch)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .when_some(self.label.clone(), |el, label| el.aria_label(label))
            .flex()
            .items_center()
            .gap(px(spacing::S8))
            .child(
                div()
                    .flex_none()
                    .w(px(TRACK_WIDTH))
                    .h(px(TRACK_HEIGHT))
                    .rounded_full()
                    .bg(track.hsla())
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .top(px(KNOB_INSET))
                            .size(px(KNOB))
                            .rounded_full()
                            .bg(knob.hsla())
                            .shadow_sm()
                            .with_animation(
                                ElementId::NamedInteger("switch-knob".into(), checked as u64),
                                Animation::new(Motion::Quick.duration(false))
                                    .with_easing(|t| CubicBezier::STANDARD.ease(t)),
                                move |el, delta| {
                                    el.left(px(KNOB_INSET + from + (to - from) * delta))
                                },
                            ),
                    ),
            )
            .when_some(self.label, |el, label| {
                el.child(
                    div()
                        .text_size(px(font_size::BASE))
                        .text_color(text_color)
                        .child(label),
                )
            })
            .when(self.disabled, |el| el.opacity(0.4))
            .when(!self.disabled, |el| {
                el.focusable()
                    .press_keeps_focus()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus_visible(move |style| style.shadow(ring))
                    .when_some(self.on_toggle, |el, handler| {
                        el.on_click(move |_, window, cx| {
                            play_click(cx);
                            handler(&!checked, window, cx);
                        })
                    })
            })
    }
}
