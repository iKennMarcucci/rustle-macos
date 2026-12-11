use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{
    AnyElement, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, ModifiersChangedEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, ScrollEvent, Styled, Subscription, Task, Window, div,
    prelude::*, px,
};
use rustle_core::i18n::Text;
use rustle_core::metrics::{font_size, spacing};
use rustle_core::ports::SystemPreferences;
use rustle_core::theme::Theme;
use rustle_macos::MacSystemPreferences;
use rustle_pty::{PtyCallbacks, PtyHandle, PtySize, SpawnSpec, home_dir, login_argv0, user_shell};
use rustle_term::{
    GridSize, Link, Modes, MouseAction, MouseButton as TermButton, MouseEvent, Palette,
    ScrollTarget, SelectionKind, SharedTerminal, Terminal, TerminalEvent, ViewportPoint,
    encode_alternate_scroll, encode_mouse,
};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant};
use rustle_ui::icon::Icon;
use rustle_ui::input;
use rustle_ui::overlay::{MenuAction, MenuEntry, PopoverMenu};
use rustle_ui::state::{ToHsla, UiExt, UiState};

use super::element::TerminalElement;
use super::keys::{modifiers, terminal_key};
use super::metrics::{FrameStats, PaneLayout};
use super::{
    ClearBuffer, ScrollPageDown, ScrollPageUp, ScrollToBottom, ScrollToTop, TerminalSettings,
};

const HISTORY_LINES: usize = 10_000;
const MIN_FRAME_INTERVAL: Duration = Duration::from_micros(3_333);
const RESIZE_INTERVAL: Duration = Duration::from_millis(33);
const STATS_REFRESH: Duration = Duration::from_secs(1);
const MAX_WHEEL_REPORTS: i32 = 12;
const INITIAL_GRID: GridSize = GridSize {
    columns: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};
const REMOVED_ENV: [&str; 11] = [
    "COLUMNS",
    "LINES",
    "TERM_SESSION_ID",
    "TMUX",
    "TMUX_PANE",
    "ITERM_SESSION_ID",
    "ITERM_PROFILE",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "VTE_VERSION",
    "WINDOWID",
];
const LOCALE_VARIABLES: [&str; 3] = ["LANG", "LC_ALL", "LC_CTYPE"];
const FALLBACK_LOCALE: &str = "en_US.UTF-8";

enum Wake {
    Output,
    Exited(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneStatus {
    Starting,
    Running,
    Exited(i32),
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneEvent {
    TitleChanged,
    StatusChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImeState {
    pub text: String,
    pub selection: Range<usize>,
}

#[derive(Default)]
struct MouseState {
    selecting: bool,
    reported: Option<TermButton>,
    last_report: Option<ViewportPoint>,
    hover: Option<ViewportPoint>,
    wheel_lines: f32,
}

#[derive(Default)]
struct ResizeState {
    applied: Option<GridSize>,
    applied_at: Option<Instant>,
    pending: Option<GridSize>,
    timer: Option<Task<()>>,
    frozen: bool,
}

pub struct TerminalPane {
    terminal: SharedTerminal,
    pty: Option<PtyHandle>,
    focus: FocusHandle,
    shell: String,
    title: Option<String>,
    status: PaneStatus,
    ime: Option<ImeState>,
    hovered_link: Option<Link>,
    menu: Option<(Point<Pixels>, Link)>,
    mouse: MouseState,
    layout: Option<PaneLayout>,
    resize: ResizeState,
    frames: FrameStats,
    sync_timer: Option<Task<()>>,
    stats_timer: Option<Task<()>>,
    io: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaneEvent> for TerminalPane {}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Builds the terminal palette from the UI theme.
///
/// # Arguments
/// * `theme` - The active theme.
///
/// # Returns
/// ANSI colors, foreground, background and the accent cursor.
pub fn palette(theme: &Theme) -> Palette {
    Palette {
        ansi: theme.ansi,
        foreground: theme.foreground,
        background: theme.background,
        cursor: theme.accent,
    }
}

/// Picks a UTF-8 locale for shells started without one, as GUI apps on macOS are.
///
/// # Returns
/// `<region locale>.UTF-8` when the system has it, else `en_US.UTF-8`.
fn default_locale() -> String {
    MacSystemPreferences
        .locale_identifier()
        .map(|identifier| format!("{identifier}.UTF-8"))
        .filter(|locale| Path::new("/usr/share/locale").join(locale).exists())
        .unwrap_or_else(|| FALLBACK_LOCALE.to_string())
}

/// Builds the environment added to every shell.
///
/// # Returns
/// Terminal identification variables plus a locale when none is inherited.
fn session_env() -> Vec<(String, String)> {
    let mut env = vec![
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
        ("TERM_PROGRAM".to_string(), "Rustle".to_string()),
        (
            "TERM_PROGRAM_VERSION".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
        ),
    ];
    if LOCALE_VARIABLES
        .iter()
        .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty()))
    {
        env.push(("LANG".to_string(), default_locale()));
    }
    env
}

/// Converts a terminal grid size to a PTY window size.
///
/// # Arguments
/// * `size` - The grid size.
///
/// # Returns
/// The same dimensions for `TIOCSWINSZ`.
fn pty_size(size: GridSize) -> PtySize {
    PtySize {
        cols: size.columns,
        rows: size.rows,
        cell_width: size.cell_width,
        cell_height: size.cell_height,
    }
}

impl TerminalPane {
    /// Creates a pane; the shell starts once the first layout gives it a size.
    ///
    /// # Arguments
    /// * `window` - The window hosting the pane.
    /// * `cx` - The pane's context.
    ///
    /// # Returns
    /// The pane.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let terminal = SharedTerminal::new(Terminal::new(
            INITIAL_GRID,
            palette(cx.theme()),
            HISTORY_LINES,
        ));
        let subscriptions = vec![
            cx.observe_global::<UiState>(|this: &mut Self, cx| {
                let palette = palette(cx.theme());
                this.terminal.lock().set_palette(palette);
                cx.notify();
            }),
            cx.observe_global::<TerminalSettings>(|this: &mut Self, cx| {
                this.arm_stats_refresh(cx);
                cx.notify();
            }),
            cx.on_focus_in(&focus, window, |this, window, cx| {
                this.focus_changed(window.is_window_active(), cx);
            }),
            cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.focus_changed(false, cx)
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                let focused = this.focus.is_focused(window) && window.is_window_active();
                this.focus_changed(focused, cx);
            }),
        ];
        let shell = user_shell()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "sh".to_string());
        let mut pane = Self {
            terminal,
            pty: None,
            focus,
            shell,
            title: None,
            status: PaneStatus::Starting,
            ime: None,
            hovered_link: None,
            menu: None,
            mouse: MouseState::default(),
            layout: None,
            resize: ResizeState::default(),
            frames: FrameStats::default(),
            sync_timer: None,
            stats_timer: None,
            io: None,
            _subscriptions: subscriptions,
        };
        pane.arm_stats_refresh(cx);
        pane
    }

    /// Returns the title for the session list and the titlebar.
    ///
    /// # Returns
    /// The program-set title, or the shell name.
    pub fn title(&self) -> String {
        self.title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| self.shell.clone())
    }

    /// Returns the shell's lifecycle state.
    ///
    /// # Returns
    /// Starting, running, exited with a code, or failed to start.
    pub fn status(&self) -> PaneStatus {
        self.status
    }

    /// Returns the shared terminal state for rendering.
    ///
    /// # Returns
    /// The terminal handle.
    pub(super) fn terminal(&self) -> &SharedTerminal {
        &self.terminal
    }

    /// Returns the IME composition shown at the cursor.
    ///
    /// # Returns
    /// The marked text and its selected range, if composing.
    pub(super) fn ime(&self) -> Option<&ImeState> {
        self.ime.as_ref()
    }

    /// Returns the link under the mouse while ⌘ is held.
    ///
    /// # Returns
    /// The hovered link, if any.
    pub(super) fn hovered_link(&self) -> Option<&Link> {
        self.hovered_link.as_ref()
    }

    /// Returns the frame statistics recorder.
    ///
    /// # Returns
    /// The statistics.
    pub(super) fn frames_mut(&mut self) -> &mut FrameStats {
        &mut self.frames
    }

    /// Formats the frame statistics overlay text.
    ///
    /// # Returns
    /// Frames per second and the last frame's build time.
    pub(super) fn frames_label(&self) -> String {
        self.frames.label()
    }

    /// Returns the focus handle of the terminal grid.
    ///
    /// # Returns
    /// The focus handle.
    pub(super) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// Records the laid-out grid, starting the shell on the first layout and resizing afterwards.
    ///
    /// # Arguments
    /// * `layout` - The pane bounds and cell grid.
    /// * `cx` - The pane's context.
    pub(super) fn set_layout(&mut self, layout: PaneLayout, cx: &mut Context<Self>) {
        self.layout = Some(layout);
        let size = layout.grid_size();
        if self.status == PaneStatus::Starting && self.pty.is_none() {
            self.terminal.lock().resize(size);
            self.resize.applied = Some(size);
            self.resize.applied_at = Some(Instant::now());
            self.spawn(size, cx);
            return;
        }
        self.request_resize(size, cx);
    }

    /// Freezes or releases PTY resizes, used while the sidebar animates.
    ///
    /// # Arguments
    /// * `frozen` - True to hold resizes until released.
    /// * `cx` - The pane's context.
    pub fn set_resize_frozen(&mut self, frozen: bool, cx: &mut Context<Self>) {
        self.resize.frozen = frozen;
        if !frozen && let Some(size) = self.resize.pending {
            self.request_resize(size, cx);
            cx.notify();
        }
    }

    /// Applies a grid size now, or after the resize interval when resizes come quickly.
    ///
    /// # Arguments
    /// * `size` - The wanted grid size.
    /// * `cx` - The pane's context.
    fn request_resize(&mut self, size: GridSize, cx: &mut Context<Self>) {
        if self.resize.applied == Some(size) {
            self.resize.pending = None;
            return;
        }
        self.resize.pending = Some(size);
        if self.resize.frozen || self.resize.timer.is_some() {
            return;
        }
        let elapsed = self
            .resize
            .applied_at
            .map_or(RESIZE_INTERVAL, |applied| applied.elapsed());
        if elapsed >= RESIZE_INTERVAL {
            self.apply_pending_resize();
            return;
        }
        let wait = RESIZE_INTERVAL - elapsed;
        self.resize.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.resize.timer = None;
                if !this.resize.frozen {
                    this.apply_pending_resize();
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Resizes the terminal grid and the PTY to the pending size.
    fn apply_pending_resize(&mut self) {
        let Some(size) = self.resize.pending.take() else {
            return;
        };
        self.terminal.lock().resize(size);
        if let Some(pty) = &self.pty {
            pty.resize(pty_size(size)).ok();
        }
        self.resize.applied = Some(size);
        self.resize.applied_at = Some(Instant::now());
    }

    /// Starts the login shell and the task that turns PTY output into redraws.
    ///
    /// # Arguments
    /// * `size` - The initial grid size.
    /// * `cx` - The pane's context.
    fn spawn(&mut self, size: GridSize, cx: &mut Context<Self>) {
        let shell = user_shell();
        let spec = SpawnSpec {
            argv0: Some(login_argv0(&shell)),
            program: shell,
            args: Vec::new(),
            cwd: home_dir(),
            env: session_env(),
            env_remove: REMOVED_ENV.iter().map(|name| name.to_string()).collect(),
            size: pty_size(size),
        };
        let (sender, mut receiver) = mpsc::unbounded::<Wake>();
        let pending = Arc::new(AtomicBool::new(false));
        let output_terminal = self.terminal.clone();
        let output_sender = sender.clone();
        let output_pending = Arc::clone(&pending);
        let closed_terminal = self.terminal.clone();
        let closed_sender = sender.clone();
        let closed_pending = Arc::clone(&pending);
        let callbacks = PtyCallbacks {
            output: Box::new(move |bytes, writer| {
                let replies = {
                    let mut terminal = output_terminal.lock();
                    terminal.feed(bytes);
                    terminal.take_replies()
                };
                writer.write(replies);
                if !output_pending.swap(true, Ordering::AcqRel) {
                    output_sender.unbounded_send(Wake::Output).ok();
                }
            }),
            closed: Box::new(move || {
                closed_terminal.lock().finish();
                closed_pending.store(true, Ordering::Release);
                closed_sender.unbounded_send(Wake::Output).ok();
            }),
            exited: Box::new(move |code| {
                sender.unbounded_send(Wake::Exited(code)).ok();
            }),
        };
        match PtyHandle::spawn(spec, callbacks) {
            Ok(pty) => {
                self.pty = Some(pty);
                self.status = PaneStatus::Running;
            }
            Err(_) => self.status = PaneStatus::Failed,
        }
        cx.emit(PaneEvent::StatusChanged);
        self.io = Some(cx.spawn(async move |this, cx| {
            let mut last = Instant::now() - MIN_FRAME_INTERVAL;
            while let Some(first) = receiver.next().await {
                let elapsed = last.elapsed();
                if elapsed < MIN_FRAME_INTERVAL {
                    cx.background_executor()
                        .timer(MIN_FRAME_INTERVAL - elapsed)
                        .await;
                }
                pending.store(false, Ordering::Release);
                let mut wakes = vec![first];
                while let Ok(wake) = receiver.try_recv() {
                    wakes.push(wake);
                }
                last = Instant::now();
                if this
                    .update(cx, |this, cx| this.on_wakes(wakes, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// Handles output and exit notices coming from the PTY threads.
    ///
    /// # Arguments
    /// * `wakes` - Notices collected since the last frame.
    /// * `cx` - The pane's context.
    fn on_wakes(&mut self, wakes: Vec<Wake>, cx: &mut Context<Self>) {
        for wake in wakes {
            if let Wake::Exited(code) = wake {
                self.status = PaneStatus::Exited(code);
                self.ime = None;
                cx.emit(PaneEvent::StatusChanged);
                cx.notify();
            }
        }
        self.sync_terminal(cx);
    }

    /// Pulls title, clipboard and redraw requests out of the terminal.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn sync_terminal(&mut self, cx: &mut Context<Self>) {
        let (events, dirty, deadline) = {
            let mut terminal = self.terminal.lock();
            (
                terminal.take_events(),
                terminal.take_dirty(),
                terminal.sync_deadline(),
            )
        };
        for event in events {
            match event {
                TerminalEvent::Title(title) => {
                    self.title = Some(title);
                    cx.emit(PaneEvent::TitleChanged);
                }
                TerminalEvent::ResetTitle => {
                    self.title = None;
                    cx.emit(PaneEvent::TitleChanged);
                }
                TerminalEvent::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                TerminalEvent::Bell => {}
            }
        }
        if let Some(deadline) = deadline {
            self.arm_sync_timer(deadline, cx);
        }
        if dirty {
            if self.hovered_link.is_some() {
                self.refresh_hover(cx);
            }
            cx.notify();
        }
    }

    /// Shows synchronized output once its deadline passes without an end marker.
    ///
    /// # Arguments
    /// * `deadline` - When the buffered update must be shown.
    /// * `cx` - The pane's context.
    fn arm_sync_timer(&mut self, deadline: Instant, cx: &mut Context<Self>) {
        if self.sync_timer.is_some() {
            return;
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        self.sync_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.sync_timer = None;
                this.terminal.lock().expire_sync();
                this.sync_terminal(cx);
            })
            .ok();
        }));
    }

    /// Repaints once a second while the frame stats overlay is visible.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn arm_stats_refresh(&mut self, cx: &mut Context<Self>) {
        if !TerminalSettings::get(cx).show_stats {
            self.stats_timer = None;
            return;
        }
        if self.stats_timer.is_some() {
            return;
        }
        self.stats_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STATS_REFRESH).await;
                let visible = this
                    .update(cx, |_, cx| {
                        cx.notify();
                        TerminalSettings::get(cx).show_stats
                    })
                    .unwrap_or(false);
                if !visible {
                    break;
                }
            }
            this.update(cx, |this, _| this.stats_timer = None).ok();
        }));
    }

    /// Sends bytes to the shell, returning the viewport to the live screen.
    ///
    /// # Arguments
    /// * `bytes` - The input bytes.
    /// * `cx` - The pane's context.
    fn send_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.status != PaneStatus::Running || bytes.is_empty() {
            return;
        }
        {
            let mut terminal = self.terminal.lock();
            if terminal.display_offset() > 0 {
                terminal.scroll(ScrollTarget::Bottom);
                cx.notify();
            }
        }
        if let Some(pty) = &self.pty {
            pty.write(bytes);
        }
    }

    /// Sends bytes the program asked for, such as focus reports, without scrolling.
    ///
    /// # Arguments
    /// * `bytes` - The report bytes.
    fn send_report(&self, bytes: Vec<u8>) {
        if self.status == PaneStatus::Running
            && let Some(pty) = &self.pty
        {
            pty.write(bytes);
        }
    }

    /// Reports focus changes to programs that asked for them and redraws the cursor.
    ///
    /// # Arguments
    /// * `focused` - Whether the pane has keyboard focus in the active window.
    /// * `cx` - The pane's context.
    fn focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        let report = self.terminal.lock().set_focused(focused);
        if let Some(bytes) = report {
            self.send_report(bytes);
        }
        cx.notify();
    }

    /// Encodes named keys, control combinations and ⌘ editing keys; leaves text to the IME.
    ///
    /// # Arguments
    /// * `event` - The key event.
    /// * `cx` - The pane's context.
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.ime.is_some() {
            return;
        }
        let Some((key, held)) = terminal_key(&event.keystroke) else {
            return;
        };
        let bytes = self.terminal.lock().encode_key(key, held);
        if let Some(bytes) = bytes {
            self.menu = None;
            self.send_input(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// Commits text typed or composed through the input method.
    ///
    /// # Arguments
    /// * `text` - The committed text.
    /// * `cx` - The pane's context.
    pub(super) fn commit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.ime = None;
        self.menu = None;
        self.send_input(text.as_bytes().to_vec(), cx);
        cx.notify();
    }

    /// Shows or clears the IME composition.
    ///
    /// # Arguments
    /// * `text` - The marked text; empty ends the composition.
    /// * `selection` - The selected range inside it, in UTF-16 units.
    /// * `cx` - The pane's context.
    pub(super) fn set_marked_text(
        &mut self,
        text: &str,
        selection: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let length = text.encode_utf16().count();
        self.ime = (!text.is_empty()).then(|| ImeState {
            text: text.to_string(),
            selection: selection.unwrap_or(length..length),
        });
        cx.notify();
    }

    /// Commits any marked text when the input method gives up on it.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    pub(super) fn unmark_text(&mut self, cx: &mut Context<Self>) {
        if let Some(ime) = self.ime.take() {
            self.commit_text(&ime.text, cx);
        }
    }

    /// Copies the selection to the clipboard.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.terminal.lock().selected_text();
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Pastes the clipboard text, bracketed when the program asked for it.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let bytes = self.terminal.lock().encode_paste(&text);
        self.send_input(bytes, cx);
    }

    /// Selects all scrollback and screen text.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.terminal.lock().select_all();
        cx.notify();
    }

    /// Clears scrollback and screen, keeping the prompt line.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn clear_buffer(&mut self, cx: &mut Context<Self>) {
        self.terminal.lock().clear_buffer();
        cx.notify();
    }

    /// Scrolls the viewport through history.
    ///
    /// # Arguments
    /// * `target` - How far to scroll.
    /// * `cx` - The pane's context.
    fn scroll(&mut self, target: ScrollTarget, cx: &mut Context<Self>) {
        self.terminal.lock().scroll(target);
        cx.notify();
    }

    /// Restarts the shell after it exited, on a fresh screen.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn restart(&mut self, cx: &mut Context<Self>) {
        let size = self.resize.applied.unwrap_or(INITIAL_GRID);
        self.terminal =
            SharedTerminal::new(Terminal::new(size, palette(cx.theme()), HISTORY_LINES));
        self.pty = None;
        self.io = None;
        self.title = None;
        self.hovered_link = None;
        self.menu = None;
        self.status = PaneStatus::Starting;
        cx.emit(PaneEvent::TitleChanged);
        if self.layout.is_some() {
            self.spawn(size, cx);
        }
        cx.notify();
    }

    /// Builds a mouse report for programs that enabled mouse tracking.
    ///
    /// # Arguments
    /// * `action` - Press, release or motion.
    /// * `button` - The button, or `None` for plain motion.
    /// * `cell` - The cell under the mouse.
    /// * `held` - Modifiers held during the event.
    /// * `modes` - The program's mouse modes.
    fn report_mouse(
        &mut self,
        action: MouseAction,
        button: Option<TermButton>,
        cell: ViewportPoint,
        held: &gpui::Modifiers,
        modes: Modes,
    ) {
        let event = MouseEvent {
            action,
            button,
            modifiers: modifiers(held),
            column: u32::from(cell.column),
            row: u32::from(cell.row),
        };
        if let Some(bytes) = encode_mouse(event, modes.mouse) {
            self.mouse.last_report = Some(cell);
            self.send_report(bytes);
        }
    }

    /// Handles a mouse press on the grid: reporting, link opening, selection or right-click.
    ///
    /// # Arguments
    /// * `event` - The mouse event.
    /// * `window` - The window.
    /// * `cx` - The pane's context.
    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.menu = None;
        let Some(layout) = self.layout else {
            return;
        };
        let (cell, side) = layout.cell_at(event.position);
        let modes = self.terminal.lock().modes();
        let reporting = modes.mouse.any() && !event.modifiers.shift;
        let button = match event.button {
            gpui::MouseButton::Left => TermButton::Left,
            gpui::MouseButton::Right => TermButton::Right,
            gpui::MouseButton::Middle => TermButton::Middle,
            _ => return,
        };
        if button == TermButton::Left && event.modifiers.platform {
            let link = self.terminal.lock().link_at(cell);
            if let Some(link) = link {
                cx.open_url(&link.target);
                return;
            }
        }
        if reporting {
            self.mouse.reported = Some(button);
            self.report_mouse(
                MouseAction::Press,
                Some(button),
                cell,
                &event.modifiers,
                modes,
            );
            return;
        }
        match button {
            TermButton::Left => self.start_selection(event, cell, side, cx),
            TermButton::Right => self.right_click(event.position, cell, cx),
            _ => {}
        }
    }

    /// Starts or extends a selection from a left click.
    ///
    /// # Arguments
    /// * `event` - The mouse event, for click count and modifiers.
    /// * `cell` - The clicked cell.
    /// * `side` - The clicked half of the cell.
    /// * `cx` - The pane's context.
    fn start_selection(
        &mut self,
        event: &MouseDownEvent,
        cell: ViewportPoint,
        side: rustle_term::Side,
        cx: &mut Context<Self>,
    ) {
        let mut terminal = self.terminal.lock();
        if event.modifiers.shift && terminal.has_selection() {
            terminal.extend_selection(cell, side);
        } else {
            let kind = match event.click_count {
                2 => SelectionKind::Word,
                count if count >= 3 => SelectionKind::Line,
                _ if event.modifiers.alt => SelectionKind::Block,
                _ => SelectionKind::Simple,
            };
            terminal.start_selection(kind, cell, side);
        }
        drop(terminal);
        self.mouse.selecting = true;
        cx.notify();
    }

    /// Right-click: link menu on a link, copy with a selection, paste otherwise.
    ///
    /// # Arguments
    /// * `position` - Where the menu opens.
    /// * `cell` - The clicked cell.
    /// * `cx` - The pane's context.
    fn right_click(
        &mut self,
        position: Point<Pixels>,
        cell: ViewportPoint,
        cx: &mut Context<Self>,
    ) {
        let link = self.terminal.lock().link_at(cell);
        if let Some(link) = link {
            self.menu = Some((position, link));
            cx.notify();
            return;
        }
        if self.terminal.lock().has_selection() {
            self.copy(cx);
        } else {
            self.paste(cx);
        }
    }

    /// Tracks the mouse: drag reports, selection extension, motion reports and link hover.
    ///
    /// # Arguments
    /// * `event` - The mouse event.
    /// * `hovered` - Whether the mouse is over the grid.
    /// * `cx` - The pane's context.
    pub(super) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout else {
            return;
        };
        let (cell, side) = layout.cell_at(event.position);
        if let Some(button) = self.mouse.reported {
            if event.pressed_button.is_some() && self.mouse.last_report != Some(cell) {
                let modes = self.terminal.lock().modes();
                self.report_mouse(
                    MouseAction::Motion,
                    Some(button),
                    cell,
                    &event.modifiers,
                    modes,
                );
            }
            return;
        }
        if self.mouse.selecting && event.pressed_button == Some(gpui::MouseButton::Left) {
            let origin = layout.origin();
            let bottom = origin.y + layout.metrics.height * f32::from(layout.rows);
            let mut terminal = self.terminal.lock();
            if event.position.y < origin.y {
                terminal.scroll(ScrollTarget::Lines(1));
            } else if event.position.y > bottom {
                terminal.scroll(ScrollTarget::Lines(-1));
            }
            terminal.extend_selection(cell, side);
            drop(terminal);
            cx.notify();
            return;
        }
        let hover = hovered.then_some(cell);
        if hover != self.mouse.hover {
            self.mouse.hover = hover;
            let modes = self.terminal.lock().modes();
            if let Some(cell) = hover
                && modes.mouse.motion
                && !event.modifiers.shift
            {
                self.report_mouse(MouseAction::Motion, None, cell, &event.modifiers, modes);
            }
            self.update_hover(event.modifiers.platform, cx);
        }
    }

    /// Ends a reported press or a selection drag.
    ///
    /// # Arguments
    /// * `event` - The mouse event.
    /// * `cx` - The pane's context.
    pub(super) fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(button) = self.mouse.reported.take() {
            if let Some(layout) = self.layout {
                let (cell, _) = layout.cell_at(event.position);
                let modes = self.terminal.lock().modes();
                self.report_mouse(
                    MouseAction::Release,
                    Some(button),
                    cell,
                    &event.modifiers,
                    modes,
                );
            }
            return;
        }
        if self.mouse.selecting {
            self.mouse.selecting = false;
            let mut terminal = self.terminal.lock();
            if !terminal.has_selection() {
                terminal.clear_selection();
            }
            drop(terminal);
            cx.notify();
        }
    }

    /// Scrolls history, reports the wheel, or sends arrows to full-screen programs.
    ///
    /// # Arguments
    /// * `event` - The wheel event.
    /// * `cx` - The pane's context.
    pub(super) fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(layout) = self.layout else {
            return;
        };
        let line_height = layout.metrics.height;
        let delta = event.delta.pixel_delta(line_height).y;
        self.mouse.wheel_lines += f32::from(delta) / f32::from(line_height);
        let lines = self.mouse.wheel_lines.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.mouse.wheel_lines -= lines as f32;
        let modes = self.terminal.lock().modes();
        if modes.mouse.any() && !event.modifiers.shift {
            let (cell, _) = layout.cell_at(event.position);
            let button = if lines > 0 {
                TermButton::WheelUp
            } else {
                TermButton::WheelDown
            };
            for _ in 0..lines.abs().min(MAX_WHEEL_REPORTS) {
                self.report_mouse(
                    MouseAction::Press,
                    Some(button),
                    cell,
                    &event.modifiers,
                    modes,
                );
            }
        } else if modes.alt_screen && modes.alternate_scroll {
            self.send_report(encode_alternate_scroll(lines, modes.app_cursor));
        } else {
            self.scroll(ScrollTarget::Lines(lines), cx);
        }
    }

    /// Recomputes the hovered link when ⌘ is pressed or released.
    ///
    /// # Arguments
    /// * `event` - The modifiers event.
    /// * `cx` - The pane's context.
    fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_hover(event.modifiers.platform, cx);
    }

    /// Highlights the link under the mouse while ⌘ is held.
    ///
    /// # Arguments
    /// * `command` - Whether ⌘ is held.
    /// * `cx` - The pane's context.
    fn update_hover(&mut self, command: bool, cx: &mut Context<Self>) {
        let link = match (command, self.mouse.hover) {
            (true, Some(cell)) => self.terminal.lock().link_at(cell),
            _ => None,
        };
        if link != self.hovered_link {
            self.hovered_link = link;
            cx.notify();
        }
    }

    /// Re-reads the hovered link after the screen changed under it.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    fn refresh_hover(&mut self, cx: &mut Context<Self>) {
        let link = self
            .mouse
            .hover
            .and_then(|cell| self.terminal.lock().link_at(cell));
        if link != self.hovered_link {
            self.hovered_link = link;
            cx.notify();
        }
    }

    /// Renders the banner shown after the shell exits or fails to start.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    ///
    /// # Returns
    /// The banner, or `None` while the shell runs.
    fn render_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let message = match self.status {
            PaneStatus::Exited(code) => format!(
                "{} · {} {code}",
                cx.tr(Text::SessionEnded),
                cx.tr(Text::ExitCode)
            ),
            PaneStatus::Failed => cx.tr(Text::SpawnFailed).to_string(),
            PaneStatus::Starting | PaneStatus::Running => return None,
        };
        let theme = cx.theme().clone();
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(spacing::S12))
                .px(px(spacing::S12))
                .py(px(spacing::S8))
                .bg(theme.surface[1].hsla())
                .border_t_1()
                .border_color(theme.border.subtle.hsla())
                .text_size(px(font_size::SM))
                .text_color(theme.text.secondary.hsla())
                .child(message)
                .child(
                    Button::new("terminal-restart", cx.tr(Text::Restart))
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
                )
                .into_any_element(),
        )
    }

    /// Renders the link context menu.
    ///
    /// # Arguments
    /// * `cx` - The pane's context.
    ///
    /// # Returns
    /// The menu, or `None` when closed.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (position, link) = self.menu.clone()?;
        let open_target = link.target.clone();
        let copy_target = link.target;
        let entity = cx.entity().downgrade();
        Some(
            PopoverMenu::new(
                "terminal-link-menu",
                vec![
                    MenuEntry::Action(
                        MenuAction::new(cx.tr(Text::OpenLink), move |_, cx| {
                            cx.open_url(&open_target)
                        })
                        .icon(Icon::ChevronRight),
                    ),
                    MenuEntry::Action(
                        MenuAction::new(cx.tr(Text::CopyLink), move |_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_target.clone()))
                        })
                        .icon(Icon::Copy),
                    ),
                ],
                move |_, cx| {
                    entity
                        .update(cx, |this, cx| {
                            this.menu = None;
                            cx.notify();
                        })
                        .ok();
                },
            )
            .at(position)
            .into_any_element(),
        )
    }
}

impl Render for TerminalPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background.hsla();
        let banner = self.render_banner(cx);
        let menu = self.render_menu(cx);
        div()
            .id("terminal-pane")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_action(cx.listener(|this, _: &input::Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &input::Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &input::SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &ClearBuffer, _, cx| this.clear_buffer(cx)))
            .on_action(
                cx.listener(|this, _: &ScrollPageUp, _, cx| this.scroll(ScrollTarget::PageUp, cx)),
            )
            .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| {
                this.scroll(ScrollTarget::PageDown, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ScrollToTop, _, cx| this.scroll(ScrollTarget::Top, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ScrollToBottom, _, cx| {
                    this.scroll(ScrollTarget::Bottom, cx)
                }),
            )
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(background)
            .child(TerminalElement::new(cx.entity()))
            .children(banner)
            .children(menu)
    }
}
