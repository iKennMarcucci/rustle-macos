use crate::button::PressKeepsFocus;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, IntoElement, ParentElement,
    RenderOnce, Role, SharedString, Styled, Window, div, prelude::*, px,
};
use rustle_core::metrics::{font_size, font_weight, radius, size, spacing, terminal_font};

use crate::button::{ClickHandler, focus_ring};
use crate::icon::{Icon, IconView};
use crate::state::{ToHsla, UiExt, play_click};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Stopped,
    Failed,
    Connected,
    Warning,
}

#[derive(IntoElement)]
pub struct StatusDot {
    status: Status,
    label: Option<SharedString>,
}

impl StatusDot {
    /// Creates a colored status indicator.
    ///
    /// # Arguments
    /// * `status` - The state to show.
    ///
    /// # Returns
    /// The indicator without a label.
    pub fn new(status: Status) -> Self {
        Self {
            status,
            label: None,
        }
    }

    /// Adds a text label after the dot.
    ///
    /// # Arguments
    /// * `label` - The label text.
    ///
    /// # Returns
    /// The labeled indicator.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let color = match self.status {
            Status::Running => theme.status.info,
            Status::Stopped => theme.text.tertiary,
            Status::Failed => theme.status.error,
            Status::Connected => theme.status.success,
            Status::Warning => theme.status.warn,
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::S6))
            .child(div().size(px(6.0)).rounded_full().bg(color.hsla()))
            .when_some(self.label, |el, label| {
                el.child(
                    div()
                        .text_size(px(font_size::SM))
                        .text_color(theme.text.secondary.hsla())
                        .child(label),
                )
            })
    }
}

#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<Icon>,
    trailing: Option<AnyElement>,
    selected: bool,
    mono: bool,
    on_click: Option<ClickHandler>,
}

impl ListRow {
    /// Creates a 44 px list row.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `title` - The primary text.
    ///
    /// # Returns
    /// The row.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            trailing: None,
            selected: false,
            mono: false,
            on_click: None,
        }
    }

    /// Draws the title in the terminal's monospaced font, for names the user types.
    ///
    /// # Returns
    /// The row.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Sets the secondary text line.
    ///
    /// # Arguments
    /// * `subtitle` - The second line.
    ///
    /// # Returns
    /// The row.
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Sets the leading icon.
    ///
    /// # Arguments
    /// * `icon` - The icon drawn in a rounded tile.
    ///
    /// # Returns
    /// The row.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets the trailing element, such as a status or a key chip.
    ///
    /// # Arguments
    /// * `element` - The element aligned to the right.
    ///
    /// # Returns
    /// The row.
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    /// Marks the row as selected.
    ///
    /// # Arguments
    /// * `selected` - True to highlight the row.
    ///
    /// # Returns
    /// The row.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Sets the click handler.
    ///
    /// # Arguments
    /// * `handler` - Called after the click sound.
    ///
    /// # Returns
    /// The row.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let hover = theme.overlay.hover.hsla();
        let press = theme.overlay.press.hsla();
        let ring = focus_ring(theme);
        let tile = theme.surface[2].hsla();
        let icon_color = if self.selected {
            theme.accent
        } else {
            theme.text.secondary
        };
        div()
            .id(self.id)
            .role(Role::ListItem)
            .aria_label(self.title.clone())
            .aria_selected(self.selected)
            .flex()
            .items_center()
            .gap(px(spacing::S12))
            .h(px(size::LIST_ROW))
            .px(px(spacing::S12))
            .mx(px(spacing::S6))
            .rounded(px(radius::CONTROL))
            .when(self.selected, |el| el.bg(theme.overlay.selected.hsla()))
            .when(!self.selected, |el| {
                el.hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(press))
            })
            .focusable()
            .press_keeps_focus()
            .tab_stop(true)
            .cursor_pointer()
            .focus_visible(move |style| style.shadow(ring))
            .when_some(self.icon, |el, icon| {
                el.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(28.0))
                        .rounded(px(radius::CONTROL))
                        .bg(tile)
                        .child(IconView::new(icon, icon_color.hsla())),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(font_size::MD))
                            .font_weight(FontWeight(font_weight::MEDIUM))
                            .text_color(theme.text.primary.hsla())
                            .when(self.mono, |el| el.font_family(terminal_font::FAMILY))
                            .child(self.title),
                    )
                    .when_some(self.subtitle, |el, subtitle| {
                        el.child(
                            div()
                                .truncate()
                                .text_size(px(font_size::SM))
                                .text_color(theme.text.tertiary.hsla())
                                .child(subtitle),
                        )
                    }),
            )
            .when_some(self.trailing, |el, trailing| el.child(trailing))
            .when_some(self.on_click, |el, handler| {
                el.on_click(move |event, window, cx| {
                    play_click(cx);
                    handler(event, window, cx);
                })
            })
    }
}

pub struct TabSpec {
    pub icon: Icon,
    pub label: SharedString,
    pub shortcut: Option<SharedString>,
}

pub type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct TabStrip {
    id: ElementId,
    tabs: Vec<TabSpec>,
    selected: usize,
    on_select: Option<SelectHandler>,
}

impl TabStrip {
    /// Creates an icon tab strip.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `tabs` - The tabs, left to right.
    /// * `selected` - Index of the active tab.
    ///
    /// # Returns
    /// The tab strip.
    pub fn new(id: impl Into<ElementId>, tabs: Vec<TabSpec>, selected: usize) -> Self {
        Self {
            id: id.into(),
            tabs,
            selected,
            on_select: None,
        }
    }

    /// Sets the handler receiving the clicked tab index.
    ///
    /// # Arguments
    /// * `handler` - Called after the click sound.
    ///
    /// # Returns
    /// The tab strip.
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TabStrip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let hover = theme.overlay.hover.hsla();
        let accent = theme.accent.hsla();
        let ring = focus_ring(theme);
        let selected = self.selected;
        let count = self.tabs.len();
        div()
            .id(self.id)
            .role(Role::TabList)
            .flex()
            .flex_none()
            .h(px(size::TAB_STRIP))
            .px(px(spacing::S6))
            .gap(px(spacing::S2))
            .border_b_1()
            .border_color(theme.border.subtle.hsla())
            .children(self.tabs.into_iter().enumerate().map(|(index, tab)| {
                let active = index == selected;
                let color: Hsla = if active {
                    theme.text.primary.hsla()
                } else {
                    theme.text.tertiary.hsla()
                };
                let handler = self.on_select.clone();
                let tooltip_label = tab.label.clone();
                let tooltip_keys = tab.shortcut.clone();
                let ring = ring.clone();
                div()
                    .id(("tab", index))
                    .role(Role::Tab)
                    .aria_label(tab.label)
                    .aria_selected(active)
                    .aria_position_in_set(index + 1)
                    .aria_size_of_set(count)
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .my(px(spacing::S4))
                    .rounded(px(radius::CONTROL))
                    .focusable()
                    .press_keeps_focus()
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .focus_visible(move |style| style.shadow(ring))
                    .tooltip(move |_window, cx| {
                        crate::tooltip::Tooltip::view(
                            tooltip_label.clone(),
                            tooltip_keys.clone(),
                            cx,
                        )
                    })
                    .child(IconView::new(tab.icon, color))
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(-spacing::S4))
                                .left(px(spacing::S12))
                                .right(px(spacing::S12))
                                .h(px(2.0))
                                .rounded_full()
                                .bg(accent),
                        )
                    })
                    .when_some(handler, |el, handler| {
                        el.on_click(move |_, window, cx| {
                            play_click(cx);
                            handler(&index, window, cx);
                        })
                    })
            }))
    }
}

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    options: Vec<SharedString>,
    selected: usize,
    on_select: Option<SelectHandler>,
}

impl Segmented {
    /// Creates a segmented control.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `options` - Option labels, left to right.
    /// * `selected` - Index of the active option.
    ///
    /// # Returns
    /// The segmented control.
    pub fn new(id: impl Into<ElementId>, options: Vec<SharedString>, selected: usize) -> Self {
        Self {
            id: id.into(),
            options,
            selected,
            on_select: None,
        }
    }

    /// Sets the handler receiving the chosen option index.
    ///
    /// # Arguments
    /// * `handler` - Called after the click sound.
    ///
    /// # Returns
    /// The segmented control.
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let hover = theme.overlay.hover.hsla();
        let ring = focus_ring(theme);
        let selected = self.selected;
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .flex()
            .flex_none()
            .p(px(spacing::S2))
            .gap(px(spacing::S2))
            .rounded(px(radius::CONTROL + 1.0))
            .bg(theme.surface[1].hsla())
            .border_1()
            .border_color(theme.border.subtle.hsla())
            .children(self.options.into_iter().enumerate().map(|(index, label)| {
                let active = index == selected;
                let handler = self.on_select.clone();
                let ring = ring.clone();
                div()
                    .id(("segment", index))
                    .role(Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .px(px(spacing::S12))
                    .h(px(size::CONTROL_SM - 2.0))
                    .flex()
                    .items_center()
                    .rounded(px(radius::CHIP))
                    .text_size(px(font_size::SM))
                    .font_weight(FontWeight(font_weight::MEDIUM))
                    .when(active, |el| {
                        el.bg(theme.surface[3].hsla())
                            .text_color(theme.text.primary.hsla())
                            .shadow_sm()
                    })
                    .when(!active, |el| {
                        el.text_color(theme.text.secondary.hsla())
                            .hover(move |style| style.bg(hover))
                    })
                    .focusable()
                    .press_keeps_focus()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus_visible(move |style| style.shadow(ring))
                    .child(label)
                    .when_some(handler, |el, handler| {
                        el.on_click(move |_, window, cx| {
                            play_click(cx);
                            handler(&index, window, cx);
                        })
                    })
            }))
    }
}

#[derive(IntoElement)]
pub struct EmptyState {
    icon: Icon,
    title: SharedString,
    body: SharedString,
    action: Option<AnyElement>,
}

impl EmptyState {
    /// Creates a centered empty-state message.
    ///
    /// # Arguments
    /// * `icon` - The illustration icon.
    /// * `title` - The headline.
    /// * `body` - The explanation.
    ///
    /// # Returns
    /// The empty state.
    pub fn new(icon: Icon, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        Self {
            icon,
            title: title.into(),
            body: body.into(),
            action: None,
        }
    }

    /// Adds an action under the text, usually a button.
    ///
    /// # Arguments
    /// * `element` - The action element.
    ///
    /// # Returns
    /// The empty state.
    pub fn action(mut self, element: impl IntoElement) -> Self {
        self.action = Some(element.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(spacing::S8))
            .p(px(spacing::S24))
            .max_w(px(320.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(40.0))
                    .mb(px(spacing::S4))
                    .rounded_full()
                    .bg(theme.surface[1].hsla())
                    .border_1()
                    .border_color(theme.border.subtle.hsla())
                    .child(IconView::new(self.icon, theme.text.secondary.hsla()).size(18.0)),
            )
            .child(
                div()
                    .text_size(px(font_size::MD))
                    .font_weight(FontWeight(font_weight::SEMIBOLD))
                    .text_color(theme.text.primary.hsla())
                    .child(self.title),
            )
            .child(
                div()
                    .text_center()
                    .text_size(px(font_size::BASE))
                    .text_color(theme.text.secondary.hsla())
                    .child(self.body),
            )
            .when_some(self.action, |el, action| {
                el.child(div().mt(px(spacing::S8)).child(action))
            })
    }
}
