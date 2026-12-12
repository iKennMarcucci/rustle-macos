mod aliases;
mod history;
mod job_form;
mod jobs;
mod play;
mod rc;
mod run_history;
mod runs;
mod schedule;

use std::path::PathBuf;
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, Axis, Context, DragMoveEvent, Entity,
    FocusHandle, Focusable, FontWeight, IntoElement, ParentElement, Pixels, Render, SharedString,
    Styled, Subscription, Task, Window, div, prelude::*, px, relative,
};
use rustle_core::i18n::Text;
use rustle_core::ids::{IdAllocator, SessionId};
use rustle_core::metrics::{CubicBezier, Motion, font_size, font_weight, size, spacing};
use rustle_jobs::RunUid;
use rustle_session::{
    Branch, CloseOutcome, Direction, PaneKey, PaneNode, PaneRecord, PaneTree, RESTORED_LINES,
    RestoredSession, SessionState, SessionUid, Snapshot, SplitAxis, StoreError, Tracker,
    pane_blocks,
};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton, PressKeepsFocus};
use rustle_ui::icon::Icon;
use rustle_ui::input::{InputEvent, TextInput};
use rustle_ui::layout::{ResizeDrag, ResizeHandle, clamp_panel};
use rustle_ui::list::{EmptyState, Status, TabSpec, TabStrip};
use rustle_ui::overlay::{ToastKind, ToastStack, toast_stack};
use rustle_ui::state::{ToHsla, UiExt, UiState, appearance_of, set_system_appearance};

use crate::actions::{
    ClosePane, CloseSession, CloseWindow, Minimize, NewIncognitoSession, NewSession, Quit,
    ResetAllData, SelectPaneAbove, SelectPaneBelow, SelectPaneLeft, SelectPaneRight, ShowAlias,
    ShowControl, ShowJobs, ShowSessions, SplitDown, SplitRight, ToggleSidebar,
};
use crate::aliases::AliasBook;
use crate::chrome::{TITLEBAR_HEIGHT, TRAFFIC_LIGHTS_WIDTH, drag_area};
use crate::jobs::center::JobCenter;
use crate::recorder::{Recorder, new_uid, now_ms};
use crate::terminal::{PaneEvent, PaneStatus, TerminalPane};

use aliases::AliasTab;
use history::History;
use job_form::Seed;
use jobs::JobsTab;
use runs::{RunConfirm, Runs};
use schedule::Schedules;

const SIDEBAR_DRAG: &str = "sidebar";
const SPLIT_DRAG_PREFIX: &str = "split:";
const MIN_PANE_WIDTH: f32 = 120.0;
const MIN_PANE_HEIGHT: f32 = 80.0;
const INACTIVE_SCRIM: f32 = 0.35;
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(400);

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

struct PaneSlot {
    key: PaneKey,
    view: Entity<TerminalPane>,
    _subscription: Subscription,
}

struct Session {
    id: SessionId,
    tree: PaneTree,
    panes: Vec<PaneSlot>,
    focused: PaneKey,
    tracker: Option<Tracker>,
    layout_save: Option<Task<()>>,
    name: Option<String>,
    pinned: bool,
    incognito: bool,
    run: Option<RunUid>,
}

impl Session {
    /// Returns the title the session list shows.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The session's name, or its focused pane's title.
    fn display_title(&self, cx: &App) -> String {
        self.name.clone().unwrap_or_else(|| {
            self.focused_pane()
                .map(|pane| pane.read(cx).title())
                .unwrap_or_default()
        })
    }

    /// Describes the session as the store keeps it.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The focused pane's title, the layout and each pane's folder and shell.
    fn snapshot(&self, cx: &App) -> Snapshot {
        let panes = self
            .panes
            .iter()
            .map(|slot| {
                let pane = slot.view.read(cx);
                PaneRecord {
                    key: slot.key,
                    cwd: pane
                        .cwd()
                        .map(|cwd| cwd.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    shell: pane.shell().to_string(),
                    suggestions: pane.suggestions(),
                }
            })
            .collect();
        Snapshot {
            title: self
                .focused_pane()
                .map(|pane| pane.read(cx).title())
                .unwrap_or_default(),
            layout: self.tree.to_layout(),
            panes,
        }
    }

    /// Returns the view of a pane.
    ///
    /// # Arguments
    /// * `key` - The pane.
    ///
    /// # Returns
    /// The view, if the pane exists.
    fn pane(&self, key: PaneKey) -> Option<&Entity<TerminalPane>> {
        self.panes
            .iter()
            .find(|slot| slot.key == key)
            .map(|slot| &slot.view)
    }

    /// Returns the view of the focused pane.
    ///
    /// # Returns
    /// The view, if the session has one.
    fn focused_pane(&self) -> Option<&Entity<TerminalPane>> {
        self.pane(self.focused)
            .or_else(|| self.panes.first().map(|slot| &slot.view))
    }

    /// Sums up the panes' shells for the session list.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// Running while any shell runs, else the focused pane's outcome.
    fn status(&self, cx: &gpui::App) -> Status {
        let running = self.panes.iter().any(|slot| {
            matches!(
                slot.view.read(cx).status(),
                PaneStatus::Starting | PaneStatus::Running
            )
        });
        if running {
            return Status::Running;
        }
        match self.focused_pane().map(|pane| pane.read(cx).status()) {
            Some(PaneStatus::Exited(0)) => Status::Stopped,
            _ => Status::Failed,
        }
    }
}

/// Builds the drag id of a split divider.
///
/// # Arguments
/// * `path` - The branches from the root to the split.
///
/// # Returns
/// `split:` followed by one digit per branch (1 first, 2 second).
fn split_drag_id(path: &[Branch]) -> SharedString {
    let digits: String = path
        .iter()
        .map(|branch| match branch {
            Branch::First => '1',
            Branch::Second => '2',
        })
        .collect();
    format!("{SPLIT_DRAG_PREFIX}{digits}").into()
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
    history: History,
    aliases: AliasTab,
    jobs: JobsTab,
    runs: Runs,
    schedules: Schedules,
    toasts: Entity<ToastStack>,
    _subscriptions: Vec<Subscription>,
}

/// Binds the keys of the sidebar's inline fields and forms.
///
/// # Arguments
/// * `cx` - Application context.
pub fn bind_keys(cx: &mut App) {
    history::bind_keys(cx);
    aliases::bind_keys(cx);
    job_form::bind_keys(cx);
    play::bind_keys(cx);
}

impl Workspace {
    /// Creates the main window view.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    /// * `opened` - Says whether the session store opened.
    ///
    /// # Returns
    /// The workspace, observing the system appearance and the UI language.
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        opened: oneshot::Receiver<Result<(), StoreError>>,
    ) -> Self {
        let placeholder = cx.tr(Text::Search);
        let search = cx.new(|cx| TextInput::new(placeholder, cx));
        let subscriptions = vec![
            cx.observe_window_appearance(window, |_, window, cx| {
                set_system_appearance(cx, appearance_of(window.appearance()));
            }),
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                if window.is_window_active() {
                    AliasBook::reload(cx);
                    if this.tab == SidebarTab::Alias {
                        this.refresh_rc(cx);
                    }
                }
            }),
            cx.observe_global::<UiState>(|this: &mut Self, cx| {
                let placeholder = cx.tr(Text::Search);
                this.search
                    .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
            }),
            cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
                let InputEvent::Changed(text) = event;
                this.search_changed(text, cx);
            }),
            cx.observe_global_in::<JobCenter>(window, |this: &mut Self, window, cx| {
                this.sync_scheduler(window, cx);
                cx.notify();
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
            history: History::new(cx.focus_handle()),
            aliases: AliasTab::new(cx.focus_handle()),
            jobs: JobsTab::new(cx.focus_handle()),
            runs: Runs::new(cx.focus_handle()),
            schedules: Schedules::default(),
            toasts: toast_stack(cx),
            _subscriptions: subscriptions,
        };
        workspace.watch_store(opened, cx);
        JobCenter::start(cx);
        workspace.new_session(false, window, cx);
        let entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            entity
                .update(cx, |this, cx| this.window_should_close(window, cx))
                .unwrap_or(true)
        });
        workspace
    }

    /// Warns once when the session store could not open, since nothing will be saved.
    ///
    /// # Arguments
    /// * `opened` - The store's reply.
    /// * `cx` - The view's context.
    fn watch_store(
        &self,
        opened: oneshot::Receiver<Result<(), StoreError>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            if matches!(opened.await, Ok(Ok(()))) {
                this.update(cx, |this, cx| this.reload_history(cx)).ok();
                return;
            }
            this.update(cx, |this, cx| {
                let message = cx.tr(Text::HistoryUnavailable);
                this.toasts
                    .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
            })
            .ok();
        })
        .detach();
    }

    /// Opens a session with a fresh login shell and focuses it.
    ///
    /// # Arguments
    /// * `incognito` - True to keep the session out of the store.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn new_session(&mut self, incognito: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.ids.next_session();
        let tree = PaneTree::new();
        let key = tree.leaves()[0];
        let uid = if incognito { None } else { recording_uid(cx) };
        let slot = self.make_pane(id, key, None, uid.is_some(), window, cx);
        self.sessions.push(Session {
            id,
            tree,
            panes: vec![slot],
            focused: key,
            tracker: None,
            layout_save: None,
            name: None,
            pinned: false,
            incognito,
            run: None,
        });
        if let Some(uid) = uid {
            self.start_record(id, uid, cx);
        }
        self.activate(id, window, cx);
    }

    /// Opens a stored session again: its layout, its blocks read-only and new shells in each pane's last folder.
    ///
    /// # Arguments
    /// * `restored` - The stored session.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn resume_session(
        &mut self,
        restored: RestoredSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let RestoredSession {
            summary,
            tree,
            panes,
            blocks,
            history,
        } = restored;
        let id = self.ids.next_session();
        let mut slots = Vec::new();
        for (key, blocks) in pane_blocks(&tree, blocks, RESTORED_LINES) {
            let record = panes.iter().find(|pane| pane.key == key);
            let cwd = record
                .filter(|pane| !pane.cwd.is_empty())
                .map(|pane| PathBuf::from(&pane.cwd));
            let suggestions = record.is_none_or(|pane| pane.suggestions);
            let slot = self.make_pane(id, key, cwd, true, window, cx);
            let commands = history.clone();
            slot.view.update(cx, |pane, cx| {
                pane.restore(blocks, commands);
                pane.set_suggestions(suggestions, cx);
            });
            slots.push(slot);
        }
        let Some(focused) = slots.first().map(|slot| slot.key) else {
            return;
        };
        let uid = summary.uid;
        self.sessions.push(Session {
            id,
            tree,
            panes: slots,
            focused,
            tracker: Some(Tracker::resume(uid)),
            layout_save: None,
            name: summary.custom_title,
            pinned: summary.pinned,
            incognito: false,
            run: None,
        });
        if let Some(recorder) = cx.try_global::<Recorder>() {
            recorder.write(move |library| library.set_state(&uid, SessionState::Open, now_ms()));
        }
        self.sync_record(id, cx);
        self.reload_history(cx);
        self.activate(id, window, cx);
    }

    /// Creates the stored session and starts following its changes.
    ///
    /// # Arguments
    /// * `id` - The open session.
    /// * `uid` - Its new stored id.
    /// * `cx` - The view's context.
    fn start_record(&mut self, id: SessionId, uid: SessionUid, cx: &mut Context<Self>) {
        let Some(snapshot) = self.session(id).map(|session| session.snapshot(cx)) else {
            return;
        };
        let (tracker, row) = Tracker::new(uid, &snapshot, now_ms());
        if let Some(recorder) = cx.try_global::<Recorder>() {
            recorder.write(move |library| library.open(row));
        }
        if let Some(session) = self.session_mut(id) {
            session.tracker = Some(tracker);
        }
        self.sync_record(id, cx);
        self.schedule_reload(cx);
    }

    /// Stores what changed in a recorded session: title, layout, pane folders.
    ///
    /// # Arguments
    /// * `id` - The session.
    /// * `cx` - The view's context.
    fn sync_record(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let Some(snapshot) = self
            .session(id)
            .filter(|session| session.tracker.is_some())
            .map(|session| session.snapshot(cx))
        else {
            return;
        };
        let Some(tracker) = self
            .session_mut(id)
            .and_then(|session| session.tracker.as_mut())
        else {
            return;
        };
        let changes = tracker.changes(snapshot);
        let uid = tracker.uid();
        if changes.is_empty() {
            return;
        }
        if let Some(recorder) = cx.try_global::<Recorder>() {
            recorder.write(move |library| {
                changes
                    .into_iter()
                    .try_for_each(|change| library.update(&uid, change))
            });
        }
    }

    /// Stores the blocks a pane finished, then the session's new state.
    ///
    /// # Arguments
    /// * `id` - The session.
    /// * `key` - The pane.
    /// * `view` - The pane's view.
    /// * `cx` - The view's context.
    fn record_blocks(
        &mut self,
        id: SessionId,
        key: PaneKey,
        view: &Entity<TerminalPane>,
        cx: &mut Context<Self>,
    ) {
        let blocks = view.update(cx, |pane, _| pane.take_finished());
        let Some(uid) = self
            .session(id)
            .and_then(|session| session.tracker.as_ref())
            .map(Tracker::uid)
        else {
            return;
        };
        if let Some(recorder) = cx.try_global::<Recorder>() {
            recorder.write(move |library| {
                blocks.into_iter().try_for_each(|(block, branch)| {
                    library.record(&uid, key, block, branch.as_deref(), now_ms())
                })
            });
        }
        self.sync_record(id, cx);
        self.schedule_reload(cx);
    }

    /// Stores a session's layout once its dividers stop moving.
    ///
    /// # Arguments
    /// * `id` - The session.
    /// * `cx` - The view's context.
    fn schedule_layout_save(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LAYOUT_SAVE_DELAY).await;
            this.update(cx, |this, cx| this.sync_record(id, cx)).ok();
        });
        if let Some(session) = self.session_mut(id)
            && session.tracker.is_some()
        {
            session.layout_save = Some(task);
        }
    }

    /// Creates a pane view and follows its events.
    ///
    /// # Arguments
    /// * `session` - The session that owns the pane.
    /// * `key` - The pane's key in the session tree.
    /// * `cwd` - The folder its shell starts in.
    /// * `record` - True when its finished blocks are stored.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The pane slot.
    fn make_pane(
        &mut self,
        session: SessionId,
        key: PaneKey,
        cwd: Option<PathBuf>,
        record: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneSlot {
        self.attach_pane(
            session,
            key,
            move |window, cx| {
                let mut pane = TerminalPane::new(cwd, window, cx);
                pane.set_recording(record);
                pane
            },
            window,
            cx,
        )
    }

    /// Creates a pane view with a builder and follows its events.
    ///
    /// # Arguments
    /// * `session` - The session it belongs to.
    /// * `key` - The pane's key in the session tree.
    /// * `build` - Creates the pane.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The pane slot.
    fn attach_pane(
        &mut self,
        session: SessionId,
        key: PaneKey,
        build: impl FnOnce(&mut Window, &mut Context<TerminalPane>) -> TerminalPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneSlot {
        let view = cx.new(|cx| build(window, cx));
        let subscription = cx.subscribe(&view, move |this, view, event: &PaneEvent, cx| {
            match event {
                PaneEvent::Focused => {
                    this.pane_focused(session, key);
                    this.sync_record(session, cx);
                }
                PaneEvent::TitleChanged | PaneEvent::SuggestionsChanged => {
                    this.sync_record(session, cx)
                }
                PaneEvent::BlocksFinished => this.record_blocks(session, key, &view, cx),
                PaneEvent::StatusChanged => {}
            }
            cx.notify();
        });
        PaneSlot {
            key,
            view,
            _subscription: subscription,
        }
    }

    /// Remembers which pane of a session has keyboard focus.
    ///
    /// # Arguments
    /// * `session` - The session.
    /// * `key` - The pane that took focus.
    fn pane_focused(&mut self, session: SessionId, key: PaneKey) {
        if let Some(session) = self.session_mut(session)
            && session.tree.contains(key)
        {
            session.focused = key;
        }
    }

    /// Finds a session.
    ///
    /// # Arguments
    /// * `id` - The session.
    ///
    /// # Returns
    /// The session, if open.
    fn session(&self, id: SessionId) -> Option<&Session> {
        self.sessions.iter().find(|session| session.id == id)
    }

    /// Finds a session to change it.
    ///
    /// # Arguments
    /// * `id` - The session.
    ///
    /// # Returns
    /// The session, if open.
    fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }

    /// Returns the visible session.
    ///
    /// # Returns
    /// The active session, if any.
    fn active_session(&self) -> Option<&Session> {
        let id = self.active?;
        self.sessions.iter().find(|session| session.id == id)
    }

    /// Shows a session and gives its focused terminal keyboard focus.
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
        if let Some(pane) = session.focused_pane() {
            pane.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Splits the focused pane of the visible session, starting the new shell in the same folder.
    ///
    /// # Arguments
    /// * `axis` - `Horizontal` puts the new pane on the right, `Vertical` below.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn split(&mut self, axis: SplitAxis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self
            .active_session()
            .filter(|session| session.run.is_none())
        else {
            return;
        };
        let (id, target, record) = (session.id, session.focused, session.tracker.is_some());
        let Some(pane) = session.pane(target) else {
            return;
        };
        let pane = pane.read(cx);
        let roomy = pane.bounds().is_none_or(|bounds| match axis {
            SplitAxis::Horizontal => f32::from(bounds.size.width) >= MIN_PANE_WIDTH * 2.0,
            SplitAxis::Vertical => f32::from(bounds.size.height) >= MIN_PANE_HEIGHT * 2.0,
        });
        let cwd = pane.cwd();
        if !roomy {
            return;
        }
        let Some(key) = self
            .session_mut(id)
            .and_then(|session| session.tree.split(target, axis))
        else {
            return;
        };
        let slot = self.make_pane(id, key, cwd, record, window, cx);
        let focus = slot.view.focus_handle(cx);
        if let Some(session) = self.session_mut(id) {
            session.panes.push(slot);
            session.focused = key;
        }
        self.sync_record(id, cx);
        focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the focused pane; the last pane closes its session, and no session closes the window.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else {
            self.close_window(window, cx);
            return;
        };
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let target = session.focused;
        match session.tree.close(target) {
            CloseOutcome::Closed { focus } => {
                session.panes.retain(|slot| slot.key != target);
                session.focused = focus;
                if let Some(pane) = session.pane(focus) {
                    pane.focus_handle(cx).focus(window, cx);
                }
                self.sync_record(id, cx);
                cx.notify();
            }
            CloseOutcome::Last => self.close_session(id, window, cx),
            CloseOutcome::Missing => {}
        }
    }

    /// Moves keyboard focus to the pane next to the focused one.
    ///
    /// # Arguments
    /// * `direction` - Where to look.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn select_pane(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session() else {
            return;
        };
        let Some(pane) = session
            .tree
            .neighbor(session.focused, direction)
            .and_then(|key| session.pane(key))
        else {
            return;
        };
        pane.focus_handle(cx).focus(window, cx);
    }

    /// Moves a split divider of the visible session while it is dragged.
    ///
    /// # Arguments
    /// * `path` - The branches from the root to the split.
    /// * `axis` - The split axis.
    /// * `event` - The drag move event, with the split's bounds.
    /// * `cx` - The view's context.
    fn drag_divider(
        &mut self,
        path: &[Branch],
        axis: SplitAxis,
        event: &DragMoveEvent<ResizeDrag>,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).id != split_drag_id(path) {
            return;
        }
        let bounds = event.bounds;
        let position = event.event.position;
        let (offset, length, minimum) = match axis {
            SplitAxis::Horizontal => (
                position.x - bounds.left(),
                bounds.size.width,
                MIN_PANE_WIDTH,
            ),
            SplitAxis::Vertical => (
                position.y - bounds.top(),
                bounds.size.height,
                MIN_PANE_HEIGHT,
            ),
        };
        let length = f32::from(length);
        if length <= 0.0 {
            return;
        }
        let Some(id) = self.active else {
            return;
        };
        if let Some(session) = self.session_mut(id)
            && session
                .tree
                .set_ratio(path, f32::from(offset) / length, minimum / length)
        {
            self.schedule_layout_save(id, cx);
            cx.notify();
        }
    }

    /// Closes a session, asking first when it shows a job that is still running.
    ///
    /// # Arguments
    /// * `id` - The session to close.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn close_session(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let live = self
            .session(id)
            .and_then(|session| self.session_run(session))
            .is_some_and(|run| run.is_live());
        if live {
            self.ask_run(RunConfirm::Close(id), window, cx);
        } else {
            self.discard_session(id, window, cx);
        }
    }

    /// Closes a session, hanging up its shells, and shows a neighbor.
    ///
    /// # Arguments
    /// * `id` - The session to close.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn discard_session(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_record(id, cx);
        let Some(index) = self.sessions.iter().position(|session| session.id == id) else {
            return;
        };
        let session = self.sessions.remove(index);
        if let Some(uid) = session.run {
            self.run_session_closed(uid);
        }
        if let (Some(tracker), Some(recorder)) = (&session.tracker, cx.try_global::<Recorder>()) {
            let uid = tracker.uid();
            recorder.write(move |library| library.set_state(&uid, SessionState::Closed, now_ms()));
            self.reload_history(cx);
        }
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
            None => self.close_window(window, cx),
        }
    }

    /// Returns the focused pane of the visible session.
    ///
    /// # Returns
    /// The pane, if a session is open.
    fn active_pane(&self) -> Option<&Entity<TerminalPane>> {
        self.active_session().and_then(Session::focused_pane)
    }

    /// Holds terminal resizes while the sidebar animates, then applies the final size.
    ///
    /// # Arguments
    /// * `frozen` - True while the animation runs.
    /// * `cx` - The view's context.
    fn freeze_resizes(&self, frozen: bool, cx: &mut Context<Self>) {
        for slot in self.sessions.iter().flat_map(|session| &session.panes) {
            slot.view
                .update(cx, |pane, cx| pane.set_resize_frozen(frozen, cx));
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
        if tab == SidebarTab::Alias {
            AliasBook::reload(cx);
            self.refresh_rc(cx);
        }
        if tab == SidebarTab::Jobs {
            JobCenter::reload(cx);
        }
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
            SidebarTab::Sessions => self.new_session(false, window, cx),
            SidebarTab::Alias => self.open_alias_form(None, window, cx),
            SidebarTab::Jobs => self.open_job_form(Seed::New, window, cx),
            SidebarTab::Control => self.coming_soon(cx),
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

    /// Renders the tab title and its create buttons.
    ///
    /// # Arguments
    /// * `action` - The create action's label key.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The header row.
    fn render_sidebar_header(&self, action: Text, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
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
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S2))
                    .when(self.tab == SidebarTab::Sessions, |el| {
                        el.child(
                            IconButton::new(
                                "sidebar-new-menu",
                                Icon::ChevronDown,
                                cx.tr(Text::NewSessionOptions),
                            )
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_add_menu(window.mouse_position(), cx)
                                },
                            )),
                        )
                    })
                    .child(
                        IconButton::new("sidebar-new", Icon::Plus, cx.tr(action))
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// Renders the content of the visible tab below the search field.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The tab's list, or its empty state.
    fn render_tab_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.tab {
            SidebarTab::Sessions if !self.sessions.is_empty() || self.history.has_closed() => {
                self.render_sessions(cx)
            }
            SidebarTab::Alias => self.render_aliases(cx),
            SidebarTab::Jobs => self.render_jobs(cx),
            SidebarTab::Sessions | SidebarTab::Control => self.render_empty_state(cx),
        }
    }

    /// Renders the visible tab's empty state with its create button.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The centered empty state.
    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, body, action) = self.tab.empty_texts();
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
                        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                ),
            )
            .into_any_element()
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
        let (_, _, action) = self.tab.empty_texts();
        let entity = cx.entity().downgrade();
        let page = match self.tab {
            SidebarTab::Alias if self.aliases.editing() => Some(self.render_alias_form(cx)),
            SidebarTab::Jobs => self.render_job_page(cx),
            SidebarTab::Sessions | SidebarTab::Alias | SidebarTab::Control => None,
        };
        let form_open = page.is_some();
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
            .children(page)
            .when(!form_open, |el| {
                el.child(self.render_sidebar_header(action, cx))
                    .child(
                        div()
                            .px(px(spacing::S12))
                            .pb(px(spacing::S8))
                            .child(self.search.clone()),
                    )
                    .child(self.render_tab_body(cx))
            });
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

    /// Renders the pane tree of the visible session.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The panes and their dividers, or `None` when no session is open.
    fn render_tree(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.active_session()?;
        let root = session.tree.root().clone();
        let panes: Vec<(PaneKey, Entity<TerminalPane>)> = session
            .panes
            .iter()
            .map(|slot| (slot.key, slot.view.clone()))
            .collect();
        let focused = (!session.tree.is_single()).then_some(session.focused);
        let mut path = Vec::new();
        Some(self.render_node(&root, &mut path, &panes, focused, cx))
    }

    /// Renders one node of a pane tree.
    ///
    /// # Arguments
    /// * `node` - The node.
    /// * `path` - The branches from the root to this node.
    /// * `panes` - The views of the session's panes.
    /// * `focused` - The focused pane when several are shown; the others are dimmed.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The pane, or the split with its divider.
    fn render_node(
        &mut self,
        node: &PaneNode,
        path: &mut Vec<Branch>,
        panes: &[(PaneKey, Entity<TerminalPane>)],
        focused: Option<PaneKey>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (axis, ratio, first, second) = match node {
            PaneNode::Leaf(key) => {
                let scrim = cx.theme().background.with_alpha(INACTIVE_SCRIM).hsla();
                let dimmed = focused.is_some_and(|focused| focused != *key);
                let view = panes
                    .iter()
                    .find(|(leaf, _)| leaf == key)
                    .map(|(_, view)| view.clone());
                return div()
                    .relative()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .children(view)
                    .when(dimmed, |el| {
                        el.child(div().absolute().top_0().left_0().size_full().bg(scrim))
                    })
                    .into_any_element();
            }
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => (*axis, *ratio, first, second),
        };
        path.push(Branch::First);
        let first = self.render_node(first, path, panes, focused, cx);
        path.pop();
        path.push(Branch::Second);
        let second = self.render_node(second, path, panes, focused, cx);
        path.pop();
        let owned_path = path.clone();
        let id = split_drag_id(path);
        let container = div()
            .id(id.clone())
            .flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .on_drag_move(cx.listener(move |this, event, _, cx| {
                this.drag_divider(&owned_path, axis, event, cx)
            }));
        match axis {
            SplitAxis::Horizontal => container
                .flex_row()
                .child(
                    div()
                        .flex_none()
                        .h_full()
                        .min_w_0()
                        .w(relative(ratio))
                        .child(first),
                )
                .child(ResizeHandle::new(id, Axis::Horizontal))
                .child(div().flex_1().h_full().min_w_0().child(second))
                .into_any_element(),
            SplitAxis::Vertical => container
                .flex_col()
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .min_h_0()
                        .h(relative(ratio))
                        .child(first),
                )
                .child(ResizeHandle::new(id, Axis::Vertical))
                .child(div().flex_1().w_full().min_h_0().child(second))
                .into_any_element(),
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
            .children(self.render_run_header(cx))
            .child(match self.render_tree(cx) {
                Some(tree) => div().flex_1().min_h_0().child(tree).into_any_element(),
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
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.new_session(false, window, cx)
                                })),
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
            .on_action(
                cx.listener(|this, _: &NewSession, window, cx| this.new_session(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &NewIncognitoSession, window, cx| {
                this.new_session(true, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CloseSession, window, cx| this.close_active(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| this.close_pane(window, cx)))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(SplitAxis::Horizontal, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| {
                this.split(SplitAxis::Vertical, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPaneLeft, window, cx| {
                this.select_pane(Direction::Left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPaneRight, window, cx| {
                this.select_pane(Direction::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPaneAbove, window, cx| {
                this.select_pane(Direction::Up, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPaneBelow, window, cx| {
                this.select_pane(Direction::Down, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ResetAllData, window, cx| this.ask_reset(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseWindow, window, cx| this.close_window(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Quit, window, cx| this.request_quit(window, cx)))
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
            .children(self.render_overlays(cx))
            .child(self.toasts.clone())
    }
}

/// Draws an id for a new recorded session when the store runs.
///
/// # Arguments
/// * `cx` - Application context.
///
/// # Returns
/// The id, or `None` without a store or a random source.
fn recording_uid(cx: &App) -> Option<SessionUid> {
    cx.try_global::<Recorder>()?;
    new_uid().ok()
}
