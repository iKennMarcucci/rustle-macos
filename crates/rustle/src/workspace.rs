use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, AppContext, Axis, Context, DragMoveEvent, Entity,
    FocusHandle, FontWeight, IntoElement, ParentElement, Pixels, Render, Styled, Subscription,
    Window, div, prelude::*, px,
};
use rustle_core::i18n::Text;
use rustle_core::metrics::{CubicBezier, Motion, font_size, font_weight, size, spacing};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton};
use rustle_ui::icon::Icon;
use rustle_ui::input::TextInput;
use rustle_ui::layout::{ResizeDrag, ResizeHandle, clamp_panel};
use rustle_ui::list::{EmptyState, TabSpec, TabStrip};
use rustle_ui::overlay::{ToastKind, ToastStack, toast_stack};
use rustle_ui::state::{ToHsla, UiExt, UiState, appearance_of, set_system_appearance};

use crate::actions::{
    CloseWindow, Minimize, NewSession, ShowAlias, ShowControl, ShowJobs, ShowSessions,
    ToggleSidebar,
};
use crate::chrome::{TITLEBAR_HEIGHT, TRAFFIC_LIGHTS_WIDTH, drag_area};

const SIDEBAR_DRAG: &str = "sidebar";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Sessions,
    Jobs,
    Control,
    Alias,
}

impl SidebarTab {
    const ALL: [SidebarTab; 4] = [
        SidebarTab::Sessions,
        SidebarTab::Jobs,
        SidebarTab::Control,
        SidebarTab::Alias,
    ];

    /// Returns the tab icon.
    ///
    /// # Returns
    /// The icon drawn in the tab strip.
    fn icon(self) -> Icon {
        match self {
            SidebarTab::Sessions => Icon::Sessions,
            SidebarTab::Jobs => Icon::Jobs,
            SidebarTab::Control => Icon::Control,
            SidebarTab::Alias => Icon::Alias,
        }
    }

    /// Returns the tab name key.
    ///
    /// # Returns
    /// The text key of the tab label.
    fn label(self) -> Text {
        match self {
            SidebarTab::Sessions => Text::TabSessions,
            SidebarTab::Jobs => Text::TabJobs,
            SidebarTab::Control => Text::TabControl,
            SidebarTab::Alias => Text::TabAlias,
        }
    }

    /// Returns the empty-state texts and the create action label.
    ///
    /// # Returns
    /// Title, body and action keys.
    fn empty_texts(self) -> (Text, Text, Text) {
        match self {
            SidebarTab::Sessions => (
                Text::SessionsEmptyTitle,
                Text::SessionsEmptyBody,
                Text::NewSession,
            ),
            SidebarTab::Jobs => (Text::JobsEmptyTitle, Text::JobsEmptyBody, Text::NewJob),
            SidebarTab::Control => (
                Text::ControlEmptyTitle,
                Text::ControlEmptyBody,
                Text::NewHost,
            ),
            SidebarTab::Alias => (Text::AliasEmptyTitle, Text::AliasEmptyBody, Text::NewAlias),
        }
    }

    /// Returns the index of the tab in the strip.
    ///
    /// # Returns
    /// 0 to 3.
    fn index(self) -> usize {
        Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }
}

pub struct Workspace {
    focus: FocusHandle,
    tab: SidebarTab,
    sidebar_open: bool,
    sidebar_width: Pixels,
    sidebar_animating: bool,
    search: Entity<TextInput>,
    toasts: Entity<ToastStack>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// Creates the main window view.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The workspace, observing the system appearance and the UI language.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = cx.tr(Text::Search);
        let search = cx.new(|cx| TextInput::new(placeholder, cx));
        let subscriptions = vec![
            cx.observe_window_appearance(window, |_, window, cx| {
                set_system_appearance(cx, appearance_of(window.appearance()));
            }),
            cx.observe_global::<UiState>(|this: &mut Self, cx| {
                let placeholder = cx.tr(Text::Search);
                this.search
                    .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
            }),
        ];
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            focus,
            tab: SidebarTab::Sessions,
            sidebar_open: true,
            sidebar_width: px(size::SIDEBAR_DEFAULT),
            sidebar_animating: false,
            search,
            toasts: toast_stack(cx),
            _subscriptions: subscriptions,
        }
    }

    /// Opens or closes the sidebar with the slow motion step.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        let duration = Motion::Slow.duration(cx.reduce_motion());
        self.sidebar_animating = !duration.is_zero();
        cx.notify();
        if self.sidebar_animating {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(duration + Duration::from_millis(16))
                    .await;
                this.update(cx, |this, cx| {
                    this.sidebar_animating = false;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Shows a tab, opening the sidebar if needed.
    ///
    /// # Arguments
    /// * `tab` - The tab to show.
    /// * `cx` - The view's context.
    fn show_tab(&mut self, tab: SidebarTab, cx: &mut Context<Self>) {
        self.tab = tab;
        if !self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        cx.notify();
    }

    /// Announces that a feature belongs to a later phase.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    fn coming_soon(&mut self, cx: &mut Context<Self>) {
        let message = cx.tr(Text::ComingSoon);
        self.toasts
            .update(cx, |toasts, cx| toasts.push(ToastKind::Info, message, cx));
    }

    /// Resizes the sidebar while its divider is dragged.
    ///
    /// # Arguments
    /// * `event` - The drag move event.
    /// * `cx` - The view's context.
    fn on_resize(
        &mut self,
        event: &DragMoveEvent<ResizeDrag>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).id != SIDEBAR_DRAG {
            return;
        }
        let proposed = event.event.position.x - event.bounds.left();
        self.sidebar_width = clamp_panel(proposed, size::SIDEBAR_MIN, size::SIDEBAR_MAX);
        cx.notify();
    }

    /// Renders the sidebar: titlebar row, tab strip, header, search and tab content.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The sidebar, animated while opening or closing.
    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let width = self.sidebar_width;
        let tabs = SidebarTab::ALL
            .iter()
            .enumerate()
            .map(|(index, tab)| TabSpec {
                icon: tab.icon(),
                label: cx.tr(tab.label()).into(),
                shortcut: Some(format!("⌘{}", index + 1).into()),
            })
            .collect();
        let (title, body, action) = self.tab.empty_texts();
        let entity = cx.entity().downgrade();
        let inner = div()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(TITLEBAR_HEIGHT))
                    .pl(px(TRAFFIC_LIGHTS_WIDTH))
                    .pr(px(spacing::S8))
                    .child(drag_area("sidebar-titlebar"))
                    .child(
                        IconButton::new("hide-sidebar", Icon::Sidebar, cx.tr(Text::HideSidebar))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    ),
            )
            .child(
                TabStrip::new("sidebar-tabs", tabs, self.tab.index()).on_select({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        entity
                            .update(cx, |this, cx| this.show_tab(SidebarTab::ALL[*index], cx))
                            .ok();
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(size::TAB_STRIP))
                    .pl(px(spacing::S12 + spacing::S6))
                    .pr(px(spacing::S8))
                    .child(
                        div()
                            .text_size(px(font_size::BASE))
                            .font_weight(FontWeight(font_weight::SEMIBOLD))
                            .text_color(theme.text.primary.hsla())
                            .child(cx.tr(self.tab.label())),
                    )
                    .child(
                        IconButton::new("sidebar-new", Icon::Plus, cx.tr(action))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.coming_soon(cx))),
                    ),
            )
            .child(
                div()
                    .px(px(spacing::S12))
                    .pb(px(spacing::S8))
                    .child(self.search.clone()),
            )
            .child(
                div().flex_1().flex().items_center().justify_center().child(
                    EmptyState::new(self.tab.icon(), cx.tr(title), cx.tr(body)).action(
                        Button::new("sidebar-empty-action", cx.tr(action))
                            .icon(Icon::Plus)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.coming_soon(cx))),
                    ),
                ),
            );
        let outer = div()
            .flex_none()
            .h_full()
            .overflow_hidden()
            .bg(theme.surface[0].hsla())
            .child(inner);
        let open = self.sidebar_open;
        if self.sidebar_animating {
            let (from, to) = if open {
                (0.0, f32::from(width))
            } else {
                (f32::from(width), 0.0)
            };
            let easing = if open {
                CubicBezier::STANDARD
            } else {
                CubicBezier::EXIT
            };
            outer
                .with_animation(
                    ("sidebar-slide", open as u64),
                    Animation::new(Motion::Slow.duration(false))
                        .with_easing(move |t| easing.ease(t)),
                    move |el, delta| el.w(px(from + (to - from) * delta)),
                )
                .into_any_element()
        } else {
            outer.w(width).into_any_element()
        }
    }

    /// Renders the pane area placeholder with its titlebar row.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The pane area.
    fn render_pane(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let collapsed = !self.sidebar_open && !self.sidebar_animating;
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(TITLEBAR_HEIGHT))
                    .px(px(spacing::S8))
                    .border_b_1()
                    .border_color(theme.border.subtle.hsla())
                    .when(collapsed, |el| {
                        el.pl(px(TRAFFIC_LIGHTS_WIDTH)).child(
                            IconButton::new(
                                "show-sidebar",
                                Icon::Sidebar,
                                cx.tr(Text::ShowSidebar),
                            )
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                        )
                    })
                    .child(
                        drag_area("pane-titlebar")
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(font_size::SM))
                            .text_color(theme.text.tertiary.hsla())
                            .child(cx.tr(Text::AppName)),
                    )
                    .when(collapsed, |el| el.child(div().w(px(size::CONTROL_SM)))),
            )
            .child(
                div().flex_1().flex().items_center().justify_center().child(
                    EmptyState::new(
                        Icon::Terminal,
                        cx.tr(Text::PaneWelcomeTitle),
                        cx.tr(Text::PaneWelcomeBody),
                    )
                    .action(
                        Button::new("pane-new-session", cx.tr(Text::NewSession))
                            .variant(ButtonVariant::Primary)
                            .icon(Icon::Plus)
                            .on_click(cx.listener(|this, _, _, cx| this.coming_soon(cx))),
                    ),
                ),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let show_sidebar = self.sidebar_open || self.sidebar_animating;
        let show_handle = self.sidebar_open && !self.sidebar_animating;
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(
                cx.listener(|this, _: &ShowSessions, _, cx| {
                    this.show_tab(SidebarTab::Sessions, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowJobs, _, cx| this.show_tab(SidebarTab::Jobs, cx)))
            .on_action(
                cx.listener(|this, _: &ShowControl, _, cx| this.show_tab(SidebarTab::Control, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowAlias, _, cx| this.show_tab(SidebarTab::Alias, cx)),
            )
            .on_action(cx.listener(|this, _: &NewSession, _, cx| this.coming_soon(cx)))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_drag_move(cx.listener(Self::on_resize))
            .relative()
            .size_full()
            .flex()
            .bg(theme.background.hsla())
            .text_color(theme.text.primary.hsla())
            .text_size(px(font_size::BASE))
            .when(show_sidebar, |el| el.child(self.render_sidebar(cx)))
            .when(show_handle, |el| {
                el.child(ResizeHandle::new(SIDEBAR_DRAG, Axis::Horizontal))
            })
            .when(!show_handle && show_sidebar, |el| {
                el.child(
                    div()
                        .w(px(size::HAIRLINE))
                        .h_full()
                        .bg(theme.border.subtle.hsla()),
                )
            })
            .child(self.render_pane(cx))
            .child(self.toasts.clone())
    }
}
