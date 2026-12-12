use std::rc::Rc;

use gpui::{
    Anchor, AnchoredPositionMode, Animation, AnimationExt, AnyElement, App, AppContext, Context,
    ElementId, FocusHandle, FontWeight, IntoElement, MouseButton, ParentElement, Pixels, Point,
    Render, RenderOnce, Role, SharedString, Styled, Window, anchored, deferred, div, point,
    prelude::*, px,
};
use rustle_core::i18n::Text;
use rustle_core::metrics::{
    CubicBezier, Motion, TOAST_LIFETIME, font_size, font_weight, radius, size, spacing,
};

use crate::button::{Button, ButtonSize, ButtonVariant, IconButton};
use crate::icon::{Icon, IconView};
use crate::state::{ToHsla, UiExt, play_click};

pub type ActionHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

pub struct MenuAction {
    label: SharedString,
    icon: Option<Icon>,
    shortcut: Option<SharedString>,
    danger: bool,
    disabled: bool,
    handler: ActionHandler,
}

impl MenuAction {
    /// Creates a menu action.
    ///
    /// # Arguments
    /// * `label` - The visible text.
    /// * `handler` - Called when the action is chosen.
    ///
    /// # Returns
    /// The action.
    pub fn new(
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: None,
            danger: false,
            disabled: false,
            handler: Rc::new(handler),
        }
    }

    /// Sets the leading icon.
    ///
    /// # Arguments
    /// * `icon` - The icon.
    ///
    /// # Returns
    /// The action.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets the shortcut hint shown on the right.
    ///
    /// # Arguments
    /// * `keys` - The rendered key combination.
    ///
    /// # Returns
    /// The action.
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Styles the action as destructive.
    ///
    /// # Returns
    /// The action.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Enables or disables the action.
    ///
    /// # Arguments
    /// * `disabled` - True to grey it out.
    ///
    /// # Returns
    /// The action.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub enum MenuEntry {
    Action(MenuAction),
    Separator,
}

#[derive(IntoElement)]
pub struct PopoverMenu {
    id: ElementId,
    entries: Vec<MenuEntry>,
    position: Option<Point<Pixels>>,
    on_dismiss: ActionHandler,
}

impl PopoverMenu {
    /// Creates a floating menu anchored at its layout position.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `entries` - Actions and separators, top to bottom.
    /// * `on_dismiss` - Called when the menu should close.
    ///
    /// # Returns
    /// The menu.
    pub fn new(
        id: impl Into<ElementId>,
        entries: Vec<MenuEntry>,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            entries,
            position: None,
            on_dismiss: Rc::new(on_dismiss),
        }
    }

    /// Anchors the menu at a point in window coordinates, e.g. the mouse position.
    ///
    /// # Arguments
    /// * `position` - The top-left corner of the menu.
    ///
    /// # Returns
    /// The menu.
    pub fn at(mut self, position: Point<Pixels>) -> Self {
        self.position = Some(position);
        self
    }
}

impl RenderOnce for PopoverMenu {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let dismiss = self.on_dismiss.clone();
        let hover = theme.overlay.hover.hsla();
        let menu = div()
            .id(self.id)
            .role(Role::Menu)
            .occlude()
            .min_w(px(size::MENU_MIN_WIDTH))
            .p(px(spacing::S4))
            .flex()
            .flex_col()
            .rounded(px(radius::MENU))
            .bg(theme.surface[1].hsla())
            .border_1()
            .border_color(theme.border.normal.hsla())
            .shadow_lg()
            .on_mouse_down_out(move |_, window, cx| dismiss(window, cx))
            .children(self.entries.into_iter().enumerate().map(|(index, entry)| {
                match entry {
                    MenuEntry::Separator => div()
                        .my(px(spacing::S4))
                        .mx(px(spacing::S4))
                        .h(px(size::HAIRLINE))
                        .bg(theme.border.subtle.hsla())
                        .into_any_element(),
                    MenuEntry::Action(action) => {
                        let color = if action.danger {
                            theme.status.error
                        } else {
                            theme.text.primary
                        };
                        let dismiss = self.on_dismiss.clone();
                        let handler = action.handler.clone();
                        div()
                            .id(("menu-item", index))
                            .role(Role::MenuItem)
                            .aria_label(action.label.clone())
                            .flex()
                            .items_center()
                            .gap(px(spacing::S8))
                            .h(px(26.0))
                            .px(px(spacing::S8))
                            .rounded(px(radius::CONTROL))
                            .text_size(px(font_size::BASE))
                            .text_color(color.hsla())
                            .when(action.disabled, |el| el.opacity(0.4))
                            .when(!action.disabled, |el| {
                                el.cursor_pointer()
                                    .hover(move |style| style.bg(hover))
                                    .on_click(move |_, window, cx| {
                                        play_click(cx);
                                        dismiss(window, cx);
                                        handler(window, cx);
                                    })
                            })
                            .when_some(action.icon, |el, icon| {
                                el.child(IconView::new(icon, color.hsla()).size(14.0))
                            })
                            .child(div().flex_1().child(action.label))
                            .when_some(action.shortcut, |el, keys| {
                                el.child(
                                    div()
                                        .text_size(px(font_size::SM))
                                        .text_color(theme.text.tertiary.hsla())
                                        .child(keys),
                                )
                            })
                            .into_any_element()
                    }
                }
            }))
            .with_animation(
                "menu-fade",
                Animation::new(Motion::Medium.duration(false))
                    .with_easing(|t| CubicBezier::STANDARD.ease(t)),
                |el, delta| el.opacity(delta),
            );
        let anchor = anchored()
            .anchor(Anchor::TopLeft)
            .snap_to_window_with_margin(px(spacing::S8));
        let anchor = match self.position {
            Some(position) => anchor
                .position(position)
                .position_mode(AnchoredPositionMode::Window),
            None => anchor,
        };
        deferred(anchor.child(menu)).with_priority(1)
    }
}

#[derive(IntoElement)]
pub struct Modal {
    id: ElementId,
    title: SharedString,
    body: SharedString,
    content: Option<AnyElement>,
    actions: Vec<AnyElement>,
    focus: Option<FocusHandle>,
    on_dismiss: ActionHandler,
}

impl Modal {
    /// Creates a centered dialog over a scrim.
    ///
    /// # Arguments
    /// * `id` - Stable element id.
    /// * `title` - The dialog title.
    /// * `body` - The explanation.
    /// * `on_dismiss` - Called on Escape or a click on the scrim.
    ///
    /// # Returns
    /// The dialog.
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: body.into(),
            content: None,
            actions: Vec::new(),
            focus: None,
            on_dismiss: Rc::new(on_dismiss),
        }
    }

    /// Puts extra content between the explanation and the buttons.
    ///
    /// # Arguments
    /// * `content` - Any element, such as a code block or switches.
    ///
    /// # Returns
    /// The dialog.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Adds an action button to the footer, right-aligned in insertion order.
    ///
    /// # Arguments
    /// * `action` - Usually a `Button`.
    ///
    /// # Returns
    /// The dialog.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Tracks a focus handle so the dialog receives Escape.
    ///
    /// # Arguments
    /// * `focus` - A handle the owner focuses when it opens the dialog.
    ///
    /// # Returns
    /// The dialog.
    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }
}

impl RenderOnce for Modal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let viewport = window.viewport_size();
        let dismiss_click = self.on_dismiss.clone();
        let dismiss_key = self.on_dismiss.clone();
        let dialog = div()
            .id("modal-dialog")
            .role(Role::Dialog)
            .aria_label(self.title.clone())
            .w(px(size::MODAL_WIDTH))
            .flex()
            .flex_col()
            .gap(px(spacing::S12))
            .p(px(spacing::S20))
            .rounded(px(radius::MODAL))
            .bg(theme.surface[0].hsla())
            .border_1()
            .border_color(theme.border.normal.hsla())
            .shadow_2xl()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(font_size::LG))
                    .font_weight(FontWeight(font_weight::SEMIBOLD))
                    .text_color(theme.text.primary.hsla())
                    .child(self.title),
            )
            .child(
                div()
                    .text_size(px(font_size::BASE))
                    .text_color(theme.text.secondary.hsla())
                    .child(self.body),
            )
            .children(self.content)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(spacing::S8))
                    .mt(px(spacing::S8))
                    .children(self.actions),
            );
        let scrim = div()
            .id(self.id)
            .occlude()
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.scrim.hsla())
            .when_some(self.focus, |el, focus| {
                el.track_focus(&focus)
                    .on_key_down(move |event, window, cx| {
                        if event.keystroke.key == "escape" {
                            dismiss_key(window, cx);
                        }
                    })
            })
            .on_click(move |_, window, cx| dismiss_click(window, cx))
            .child(dialog)
            .with_animation(
                "modal-fade",
                Animation::new(Motion::Slow.duration(false))
                    .with_easing(|t| CubicBezier::STANDARD.ease(t)),
                |el, delta| el.opacity(delta),
            );
        deferred(
            anchored()
                .position(point(px(0.0), px(0.0)))
                .position_mode(AnchoredPositionMode::Window)
                .child(scrim),
        )
        .with_priority(2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

struct ToastItem {
    id: usize,
    kind: ToastKind,
    message: SharedString,
    action: Option<(SharedString, ActionHandler)>,
}

#[derive(Default)]
pub struct ToastStack {
    toasts: Vec<ToastItem>,
    next_id: usize,
}

impl ToastStack {
    /// Shows a toast that closes itself after the toast lifetime.
    ///
    /// # Arguments
    /// * `kind` - Info, success or error.
    /// * `message` - The text.
    /// * `cx` - The stack's context.
    pub fn push(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.insert(kind, message.into(), None, cx);
    }

    /// Shows a toast with a button that runs an action and closes the toast.
    ///
    /// # Arguments
    /// * `kind` - Info, success or error.
    /// * `message` - The text.
    /// * `label` - The button text.
    /// * `action` - What the button does.
    /// * `cx` - The stack's context.
    pub fn push_action(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let action: ActionHandler = Rc::new(action);
        self.insert(kind, message.into(), Some((label.into(), action)), cx);
    }

    /// Adds a toast and closes it after the toast lifetime.
    ///
    /// # Arguments
    /// * `kind` - Info, success or error.
    /// * `message` - The text.
    /// * `action` - The button text and what it does, if any.
    /// * `cx` - The stack's context.
    fn insert(
        &mut self,
        kind: ToastKind,
        message: SharedString,
        action: Option<(SharedString, ActionHandler)>,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        self.toasts.push(ToastItem {
            id,
            kind,
            message,
            action,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_LIFETIME).await;
            this.update(cx, |this, cx| this.dismiss(id, cx)).ok();
        })
        .detach();
    }

    /// Removes a toast.
    ///
    /// # Arguments
    /// * `id` - The toast id.
    /// * `cx` - The stack's context.
    pub fn dismiss(&mut self, id: usize, cx: &mut Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|toast| toast.id != id);
        if self.toasts.len() != before {
            cx.notify();
        }
    }
}

impl Render for ToastStack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let close_label = cx.tr(Text::Close);
        let this = cx.entity().downgrade();
        div()
            .absolute()
            .bottom(px(spacing::S16))
            .right(px(spacing::S16))
            .flex()
            .flex_col()
            .gap(px(spacing::S8))
            .children(self.toasts.iter().map(|toast| {
                let (icon, color) = match toast.kind {
                    ToastKind::Info => (Icon::Info, theme.status.info),
                    ToastKind::Success => (Icon::Success, theme.status.success),
                    ToastKind::Error => (Icon::Error, theme.status.error),
                };
                let id = toast.id;
                let this = this.clone();
                let action = toast.action.clone().map(|(label, run)| {
                    let this = this.clone();
                    Button::new(("toast-action", id), label)
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .on_click(move |_, window, cx| {
                            run(window, cx);
                            this.update(cx, |stack, cx| stack.dismiss(id, cx)).ok();
                        })
                });
                div()
                    .id(("toast", id))
                    .role(Role::Alert)
                    .aria_label(toast.message.clone())
                    .occlude()
                    .w(px(size::TOAST_WIDTH))
                    .flex()
                    .items_center()
                    .gap(px(spacing::S8))
                    .pl(px(spacing::S12))
                    .pr(px(spacing::S6))
                    .py(px(spacing::S8))
                    .rounded(px(radius::MENU))
                    .bg(theme.surface[2].hsla())
                    .border_1()
                    .border_color(theme.border.normal.hsla())
                    .shadow_lg()
                    .child(IconView::new(icon, color.hsla()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(font_size::BASE))
                            .text_color(theme.text.primary.hsla())
                            .child(toast.message.clone()),
                    )
                    .children(action)
                    .child(
                        IconButton::new(("toast-close", id), Icon::Close, close_label)
                            .size(ButtonSize::Small)
                            .on_click(move |_, _, cx| {
                                this.update(cx, |stack, cx| stack.dismiss(id, cx)).ok();
                            }),
                    )
                    .with_animation(
                        ("toast-fade", id as u64),
                        Animation::new(Motion::Medium.duration(false))
                            .with_easing(|t| CubicBezier::STANDARD.ease(t)),
                        |el, delta| el.opacity(delta),
                    )
            }))
    }
}

/// Creates an empty toast stack entity.
///
/// # Arguments
/// * `cx` - Application context.
///
/// # Returns
/// The stack, to be rendered as the last child of a relative root.
pub fn toast_stack(cx: &mut App) -> gpui::Entity<ToastStack> {
    cx.new(|_| ToastStack::default())
}
