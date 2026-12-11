use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, AppContext, Axis, Context, DragMoveEvent, Entity,
    FocusHandle, Focusable, FontWeight, IntoElement, ParentElement, Pixels, Render, Styled,
    Subscription, Window, div, prelude::*, px,
};
use rustle_core::i18n::Text;
use rustle_core::ids::{IdAllocator, SessionId};
use rustle_core::metrics::{CubicBezier, Motion, font_size, font_weight, size, spacing};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton, PressKeepsFocus};
use rustle_ui::icon::Icon;
use rustle_ui::input::TextInput;
use rustle_ui::layout::{ResizeDrag, ResizeHandle, clamp_panel};
use rustle_ui::list::{EmptyState, ListRow, Status, StatusDot, TabSpec, TabStrip};
use rustle_ui::overlay::{ToastKind, ToastStack, toast_stack};
use rustle_ui::state::{ToHsla, UiExt, UiState, appearance_of, set_system_appearance};

use crate::actions::{
    CloseSession, CloseWindow, Minimize, NewSession, ShowAlias, ShowControl, ShowJobs,
    ShowSessions, ToggleSidebar,
};
use crate::chrome::{TITLEBAR_HEIGHT, TRAFFIC_LIGHTS_WIDTH, drag_area};
use crate::terminal::{PaneEvent, PaneStatus, TerminalPane};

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

struct Session {
    id: SessionId,
    pane: Entity<TerminalPane>,
    _subscription: Subscription,
}

pub struct Workspace {
    focus: FocusHandle,
    ids: IdAllocator,
    sessions: Vec<Session>,
    active: Option<SessionId>,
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
        let mut workspace = Self {
            focus,
            ids: IdAllocator::new(),
            sessions: Vec::new(),
            active: None,
            tab: SidebarTab::Sessions,
            sidebar_open: true,
            sidebar_width: px(size::SIDEBAR_DEFAULT),
            sidebar_animating: false,
            search,
            toasts: toast_stack(cx),
            _subscriptions: subscriptions,
        };
        workspace.new_session(window, cx);
        workspace
    }

    /// Opens a session with a fresh login shell and focuses it.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.ids.next_session();
        let pane = cx.new(|cx| TerminalPane::new(window, cx));
        let subscription = cx.subscribe(&pane, |_, _, _: &PaneEvent, cx| cx.notify());
        self.sessions.push(Session {
            id,
            pane,
            _subscription: subscription,
        });
        self.activate(id, window, cx);
    }

    /// Shows a session and gives its terminal keyboard focus.
    ///
    /// # Arguments
    /// * `id` - The session to show.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn activate(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.iter().find(|session| session.id == id) else {
            return;
        };
        self.active = Some(id);
        session.pane.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Closes a session, hanging up its shell, and shows a neighbor.
    ///
    /// # Arguments
    /// * `id` - The session to close.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_session(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.sessions.iter().position(|session| session.id == id) else {
            return;
        };
        self.sessions.remove(index);
        if self.active == Some(id) {
            self.active = None;
            let neighbor = self
                .sessions
                .get(index)
                .or_else(|| self.sessions.last())
                .map(|session| session.id);
            match neighbor {
                Some(neighbor) => self.activate(neighbor, window, cx),
                None => self.focus.focus(window, cx),
            }
        }
        cx.notify();
    }

    /// Closes the active session, or the window when no session is open.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active {
            Some(id) => self.close_session(id, window, cx),
            None => window.remove_window(),
        }
    }

    /// Returns the pane of the visible session.
    ///
    /// # Returns
    /// The active pane, if a session is open.
    fn active_pane(&self) -> Option<&Entity<TerminalPane>> {
        let id = self.active?;
        self.sessions
            .iter()
            .find(|session| session.id == id)
            .map(|session| &session.pane)
    }

    /// Holds terminal resizes while the sidebar animates, then applies the final size.
    ///
    /// # Arguments
    /// * `frozen` - True while the animation runs.
    /// * `cx` - The view's context.
    fn freeze_resizes(&self, frozen: bool, cx: &mut Context<Self>) {
        for session in &self.sessions {
            session
                .pane
                .update(cx, |pane, cx| pane.set_resize_frozen(frozen, cx));
        }
    }

    /// Renders the open sessions as list rows.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The session list.
    fn render_sessions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let close_label = cx.tr(Text::CloseSession);
        let rows: Vec<AnyElement> = self
            .sessions
            .iter()
            .map(|session| {
                let pane = session.pane.read(cx);
                let status = match pane.status() {
                    PaneStatus::Starting | PaneStatus::Running => Status::Running,
                    PaneStatus::Exited(0) => Status::Stopped,
                    PaneStatus::Exited(_) | PaneStatus::Failed => Status::Failed,
                };
                let id = session.id;
                ListRow::new(("session", id.0), pane.title())
                    .icon(Icon::Terminal)
                    .selected(self.active == Some(id))
                    .trailing(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(spacing::S6))
                            .child(StatusDot::new(status))
                            .child(
                                IconButton::new(("close-session", id.0), Icon::Close, close_label)
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_session(id, window, cx);
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.activate(id, window, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .id("session-list")
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(spacing::S2))
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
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
            self.freeze_resizes(true, cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(duration + Duration::from_millis(16))
                    .await;
                this.update(cx, |this, cx| {
                    this.sidebar_animating = false;
                    this.freeze_resizes(false, cx);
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

    /// Runs the create action of the visible tab.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tab {
            SidebarTab::Sessions => self.new_session(window, cx),
            _ => self.coming_soon(cx),
        }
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
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                    ),
            )
            .child(
                div()
                    .px(px(spacing::S12))
                    .pb(px(spacing::S8))
                    .child(self.search.clone()),
            )
            .child(
                if self.tab == SidebarTab::Sessions && !self.sessions.is_empty() {
                    self.render_sessions(cx)
                } else {
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            EmptyState::new(self.tab.icon(), cx.tr(title), cx.tr(body)).action(
                                Button::new("sidebar-empty-action", cx.tr(action))
                                    .icon(Icon::Plus)
                                    .size(ButtonSize::Small)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.create(window, cx)),
                                    ),
                            ),
                        )
                        .into_any_element()
                },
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
        let pane = self.active_pane().cloned();
        let title = pane
            .as_ref()
            .map(|pane| pane.read(cx).title())
            .unwrap_or_else(|| cx.tr(Text::AppName).to_string());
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
                            .min_w_0()
                            .text_size(px(font_size::SM))
                            .text_color(theme.text.tertiary.hsla())
                            .child(div().truncate().child(title)),
                    )
                    .when(collapsed, |el| el.child(div().w(px(size::CONTROL_SM)))),
            )
            .child(match pane {
                Some(pane) => div().flex_1().min_h_0().child(pane).into_any_element(),
                None => div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        EmptyState::new(
                            Icon::Terminal,
                            cx.tr(Text::PaneWelcomeTitle),
                            cx.tr(Text::PaneWelcomeBody),
                        )
                        .action(
                            Button::new("pane-new-session", cx.tr(Text::NewSession))
                                .variant(ButtonVariant::Primary)
                                .icon(Icon::Plus)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.new_session(window, cx)),
                                ),
                        ),
                    )
                    .into_any_element(),
            })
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
            .press_keeps_focus()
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
            .on_action(cx.listener(|this, _: &NewSession, window, cx| this.new_session(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseSession, window, cx| this.close_active(window, cx)),
            )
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
