use std::ops::Range;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side as GridSide};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Handler, NamedColor, Processor, StdSyncHandler};
use rustle_core::color::Rgba;
use rustle_core::shell::ShellMarker;

use crate::blocks::{Block, BlockEngine, BlockId, BlockInfo, Limits, Phase, UNBOUNDED_HISTORY};
use crate::frozen::{self, FrozenLine};
use crate::input::{self, Key, KeyModes, Modifiers, MouseModes};
use crate::links::{LinkFinder, LinkKind};
use crate::markers::MarkerScanner;
use crate::palette::{ColorResolver, Palette, to_rgb};
use crate::snapshot::{
    self, CursorSnapshot, LinkMarks, Row, Snapshot, line_to_viewport, viewport_to_line,
};
use crate::utf8::{self, Utf8Carry};

const HIDE_CURSOR: &[u8] = b"\x1b[?25l";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveExtent {
    pub history: usize,
    pub used: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows.max(1))
    }

    fn columns(&self) -> usize {
        usize::from(self.columns.max(2))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    Title(String),
    ResetTitle,
    Bell,
    Copy(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modes {
    pub alt_screen: bool,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub focus_reporting: bool,
    pub alternate_scroll: bool,
    pub mouse: MouseModes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportPoint {
    pub row: u16,
    pub column: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    Simple,
    Block,
    Word,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    Lines(i32),
    PageUp,
    PageDown,
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub target: String,
    pub kind: LinkKind,
    pub start: ViewportPoint,
    pub end: ViewportPoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLink {
    pub target: String,
    pub kind: LinkKind,
    pub start: (usize, u16),
    pub end: (usize, u16),
}

#[derive(Clone)]
struct Listener(Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

pub struct Terminal {
    term: Term<Listener>,
    parser: Processor<StdSyncHandler>,
    events: Receiver<Event>,
    carry: Utf8Carry,
    scanner: Option<MarkerScanner>,
    markers: Vec<ShellMarker>,
    engine: Option<BlockEngine>,
    replies: Vec<u8>,
    notices: Vec<TerminalEvent>,
    size: GridSize,
    palette: Palette,
    dirty: bool,
    links: LinkFinder,
    live_floor: Option<(BlockId, usize)>,
}

impl Terminal {
    /// Creates a terminal with an empty grid.
    ///
    /// # Arguments
    /// * `size` - Grid size and cell size in pixels.
    /// * `palette` - Colors used for rendering and color queries.
    /// * `history` - Scrollback lines kept above the screen.
    ///
    /// # Returns
    /// The terminal, ready to be fed program output.
    pub fn new(size: GridSize, palette: Palette, history: usize) -> Self {
        let (sender, events) = mpsc::channel();
        let config = Config {
            scrolling_history: history,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, Listener(sender)),
            parser: Processor::new(),
            events,
            carry: Utf8Carry::default(),
            scanner: None,
            markers: Vec::new(),
            engine: None,
            replies: Vec::new(),
            notices: Vec::new(),
            size,
            palette,
            dirty: true,
            links: LinkFinder::default(),
            live_floor: None,
        }
    }

    /// Parses program output, never splitting a UTF-8 character across parser calls.
    ///
    /// # Arguments
    /// * `bytes` - Bytes read from the PTY.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.expire_sync();
        let Self {
            carry,
            parser,
            term,
            scanner,
            markers,
            engine,
            ..
        } = self;
        carry.split(bytes, |chunk| match engine {
            Some(engine) => bounded(chunk, engine.limits().chunk, |part| {
                scan(scanner, part, |piece, marker| {
                    parser.advance(term, piece);
                    if let Some(marker) = marker {
                        engine.apply(&marker, term, parser);
                        markers.push(marker);
                    }
                });
                engine.spill(term);
            }),
            None => scan(scanner, chunk, |piece, marker| {
                parser.advance(term, piece);
                markers.extend(marker);
            }),
        });
        self.dirty |= self.parser.sync_bytes_count() < bytes.len();
        self.drain_events();
        self.raise_live_floor();
    }

    /// Remembers the tallest live region of the running block so it never shrinks while it runs.
    fn raise_live_floor(&mut self) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let used = self.used_rows();
        let floor = self.running_block().map(|(info, _)| match self.live_floor {
            Some((id, floor)) if id == info.id => (id, floor.max(used)),
            _ => (info.id, used),
        });
        self.live_floor = floor;
    }

    /// Counts the screen rows down to the cursor or the last written row.
    ///
    /// # Returns
    /// The rows in use.
    fn used_rows(&self) -> usize {
        let grid = self.term.grid();
        let cursor = usize::try_from(grid.cursor.point.line.0).unwrap_or(0) + 1;
        let written = (0..self.term.screen_lines())
            .rev()
            .find(|row| !grid[Line(i32::try_from(*row).unwrap_or(i32::MAX))].is_clear())
            .map_or(0, |row| row + 1);
        cursor.max(written)
    }

    /// Starts recognizing shell integration markers that carry this nonce.
    ///
    /// # Arguments
    /// * `nonce` - The nonce given to the shell; markers with any other nonce are ignored.
    pub fn set_marker_nonce(&mut self, nonce: &str) {
        self.scanner = Some(MarkerScanner::new(nonce));
    }

    /// Splits output into command blocks driven by the shell integration markers.
    pub fn start_shell_blocks(&mut self) {
        self.use_engine(BlockEngine::integrated(Limits::DEFAULT));
    }

    /// Shows the whole output of a program as one block that ends when the program does.
    ///
    /// # Arguments
    /// * `title` - The block header.
    /// * `cwd` - The program's working directory.
    pub fn start_process_block(&mut self, title: &str, cwd: &str) {
        self.use_engine(BlockEngine::process(title, cwd, Limits::DEFAULT));
    }

    /// Shows stored blocks as finished blocks, with nothing running or blinking below them.
    ///
    /// # Arguments
    /// * `blocks` - The blocks, oldest first.
    pub fn show_stored_blocks(&mut self, blocks: Vec<Block>) {
        self.use_engine(BlockEngine::stored(blocks, Limits::DEFAULT));
        self.feed(HIDE_CURSOR);
    }

    /// Starts a process-lifetime block, resetting the terminal when an earlier one finished.
    ///
    /// # Arguments
    /// * `title` - The block header.
    /// * `cwd` - The folder the process runs in.
    ///
    /// # Returns
    /// False when a block is still running.
    pub fn begin_process_block(&mut self, title: &str, cwd: &str) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.start_process_block(title, cwd);
            return true;
        };
        if engine.phase() != Phase::Idle {
            return false;
        }
        self.carry.take();
        self.parser.advance(&mut self.term, b"\x1bc");
        engine.begin_process(title, cwd);
        self.live_floor = None;
        self.dirty = true;
        self.drain_events();
        self.replies.clear();
        true
    }

    /// Changes how many history lines the live grid holds before moving the oldest ones into blocks.
    ///
    /// # Arguments
    /// * `spill_at` - History size that triggers a move.
    /// * `keep` - History size left after a move.
    pub fn set_spill_limits(&mut self, spill_at: usize, keep: usize) {
        if let Some(engine) = self.engine.as_mut() {
            let limits = engine.limits();
            engine.set_limits(Limits {
                spill_at: spill_at.max(1),
                keep: keep.min(spill_at.max(1) - 1),
                ..limits
            });
        }
    }

    /// Installs a block engine; history is never dropped because the engine moves it into blocks.
    ///
    /// # Arguments
    /// * `engine` - The engine.
    fn use_engine(&mut self, engine: BlockEngine) {
        self.term.grid_mut().update_history(UNBOUNDED_HISTORY);
        self.engine = Some(engine);
        self.dirty = true;
    }

    /// Returns the block lifecycle phase.
    ///
    /// # Returns
    /// The phase, or `None` for a classic terminal without blocks.
    pub fn phase(&self) -> Option<Phase> {
        self.engine.as_ref().map(BlockEngine::phase)
    }

    /// Returns the finished blocks, oldest first.
    ///
    /// # Returns
    /// The blocks; empty for a classic terminal.
    pub fn blocks(&self) -> &[Block] {
        self.engine.as_ref().map_or(&[], BlockEngine::blocks)
    }

    /// Shows blocks from an earlier session above the ones this terminal records.
    ///
    /// # Arguments
    /// * `blocks` - The earlier blocks, oldest first.
    ///
    /// # Returns
    /// False when there is no block engine or a block already started.
    pub fn restore_blocks(&mut self, blocks: Vec<Block>) -> bool {
        let restored = self
            .engine
            .as_mut()
            .is_some_and(|engine| engine.restore(blocks));
        self.dirty |= restored;
        restored
    }

    /// Tells whether a block came from an earlier session.
    ///
    /// # Arguments
    /// * `id` - The block.
    ///
    /// # Returns
    /// True for restored blocks.
    pub fn is_restored(&self, id: BlockId) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| engine.is_restored(id))
    }

    /// Returns the block whose output is in the live grid.
    ///
    /// # Returns
    /// Its header and the lines already moved out of the grid, or `None`.
    pub fn running_block(&self) -> Option<(&BlockInfo, &[FrozenLine])> {
        self.engine.as_ref().and_then(BlockEngine::running)
    }

    /// Returns the working directory the shell last reported.
    ///
    /// # Returns
    /// The path, empty when unknown.
    pub fn cwd(&self) -> &str {
        self.engine.as_ref().map_or("", BlockEngine::cwd)
    }

    /// Returns a counter that changes whenever blocks are added, removed or finished.
    ///
    /// # Returns
    /// The revision, zero for a classic terminal.
    pub fn blocks_revision(&self) -> u64 {
        self.engine.as_ref().map_or(0, BlockEngine::revision)
    }

    /// Tells whether the shell's line editor owns the live grid.
    ///
    /// # Returns
    /// True while the shell waits at its prompt.
    pub fn editing(&self) -> bool {
        self.engine.as_ref().is_some_and(BlockEngine::editing)
    }

    /// Records the exit status of a program shown as a process block.
    ///
    /// # Arguments
    /// * `code` - The exit status.
    pub fn process_exited(&mut self, code: i32) {
        if let Some(engine) = self.engine.as_mut() {
            engine.process_exited(code);
            self.dirty = true;
        }
    }

    /// Returns the live grid's logical lines, history included, for tests and diagnostics.
    ///
    /// # Returns
    /// The text of each logical line, without trailing empty lines.
    pub fn live_lines(&self) -> Vec<String> {
        let history = i32::try_from(self.term.grid().history_size()).unwrap_or(i32::MAX);
        let bottom = i32::try_from(self.term.screen_lines()).unwrap_or(i32::MAX) - 1;
        let mut lines = frozen::freeze(&self.term, Line(-history), Line(bottom));
        frozen::trim_trailing_empty(&mut lines);
        lines.iter().map(|line| line.text().to_string()).collect()
    }

    /// Returns the default background and foreground, including program overrides.
    ///
    /// # Returns
    /// Background and foreground colors.
    pub fn default_colors(&self) -> (Rgba, Rgba) {
        let resolver = ColorResolver {
            palette: &self.palette,
            overrides: self.term.colors(),
        };
        (
            resolver.slot(NamedColor::Background as usize),
            resolver.slot(NamedColor::Foreground as usize),
        )
    }

    /// Measures the part of the live grid worth showing under the blocks.
    ///
    /// # Returns
    /// History lines, and screen rows down to the cursor or the last written row.
    pub fn live_extent(&self) -> LiveExtent {
        let floor = match (self.live_floor, self.running_block()) {
            (Some((id, floor)), Some((info, _)))
                if id == info.id && !self.term.mode().contains(TermMode::ALT_SCREEN) =>
            {
                floor.min(self.term.screen_lines())
            }
            _ => 0,
        };
        LiveExtent {
            history: self.term.grid().history_size(),
            used: self.used_rows().max(floor),
        }
    }

    /// Builds paintable rows of the live grid, links underlined.
    ///
    /// # Arguments
    /// * `first` - First row, counted from the oldest history line.
    /// * `count` - Number of rows.
    /// * `hovered` - The hovered link, painted in the link color.
    ///
    /// # Returns
    /// The rows that exist and the cursor, with rows counted from `first`.
    pub fn live_rows(
        &mut self,
        first: usize,
        count: usize,
        hovered: Option<&LiveLink>,
    ) -> (Vec<Row>, Option<CursorSnapshot>) {
        let available =
            (self.term.grid().history_size() + self.term.screen_lines()).saturating_sub(first);
        let count = count.min(available);
        let top = self.live_line(first);
        let bottom = top + signed(count) - 1;
        let marks = LinkMarks {
            visible: self.links.links_between(&self.term, top, bottom),
            hovered: hovered.map(|link| (self.live_point(link.start), self.live_point(link.end))),
        };
        snapshot::build_lines(&self.term, &self.palette, top, count, &marks)
    }

    /// Finds the link under a cell of the live grid.
    ///
    /// # Arguments
    /// * `index` - The row, counted from the oldest history line.
    /// * `column` - The column.
    ///
    /// # Returns
    /// The link and its cells, or `None`.
    pub fn live_link_at(&mut self, index: usize, column: u16) -> Option<LiveLink> {
        let history = self.term.grid().history_size();
        if index >= history + self.term.screen_lines() || usize::from(column) >= self.term.columns()
        {
            return None;
        }
        let point = Point::new(self.live_line(index), Column(usize::from(column)));
        let link = self.links.link_at(&self.term, point)?;
        let cell = |point: Point| {
            (
                usize::try_from(i64::from(point.line.0) + i64::try_from(history).unwrap_or(0))
                    .unwrap_or(0),
                u16::try_from(point.column.0).unwrap_or(u16::MAX),
            )
        };
        Some(LiveLink {
            target: link.target,
            kind: link.kind,
            start: cell(link.start),
            end: cell(link.end),
        })
    }

    /// Converts a live row index to a grid line.
    ///
    /// # Arguments
    /// * `index` - The row, counted from the oldest history line.
    ///
    /// # Returns
    /// The grid line; negative lines are history.
    fn live_line(&self, index: usize) -> Line {
        Line(signed(index) - signed(self.term.grid().history_size()))
    }

    /// Converts a live cell to a grid point.
    ///
    /// # Arguments
    /// * `cell` - Row counted from the oldest history line, and column.
    ///
    /// # Returns
    /// The grid point.
    fn live_point(&self, cell: (usize, u16)) -> Point {
        Point::new(self.live_line(cell.0), Column(usize::from(cell.1)))
    }

    /// Returns the text of some cells of a live row.
    ///
    /// # Arguments
    /// * `index` - The row, counted from the oldest history line.
    /// * `cells` - The columns to copy.
    ///
    /// # Returns
    /// The text without trailing blanks, and whether the row continues on the next one.
    pub fn live_text(&self, index: usize, cells: Range<u16>) -> (String, bool) {
        let history = self.term.grid().history_size();
        if index >= history + self.term.screen_lines() {
            return (String::new(), false);
        }
        let line = Line(signed(index) - signed(history));
        let wraps = frozen::wraps(&self.term, line);
        let end = usize::from(cells.end).min(self.term.columns());
        if usize::from(cells.start) >= end {
            return (String::new(), wraps);
        }
        let text = self.term.bounds_to_string(
            Point::new(line, Column(usize::from(cells.start))),
            Point::new(line, Column(end - 1)),
        );
        (text.trim_end().to_string(), wraps)
    }

    /// Builds paintable rows for wrapped rows of a frozen line.
    ///
    /// # Arguments
    /// * `line` - The frozen line.
    /// * `columns` - Row width in cells.
    /// * `rows` - The wrapped rows wanted.
    /// * `hovered` - Characters of the hovered link.
    ///
    /// # Returns
    /// One row per wanted row, in the current palette.
    pub fn frozen_rows(
        &self,
        line: &FrozenLine,
        columns: u16,
        rows: Range<usize>,
        hovered: Option<Range<usize>>,
    ) -> Vec<Row> {
        let resolver = ColorResolver {
            palette: &self.palette,
            overrides: self.term.colors(),
        };
        snapshot::frozen_rows(line, columns, rows, hovered, &resolver)
    }

    /// Takes the shell integration markers parsed since the last call.
    ///
    /// # Returns
    /// The markers in stream order.
    pub fn take_markers(&mut self) -> Vec<ShellMarker> {
        std::mem::take(&mut self.markers)
    }

    /// Counts markers rejected for a wrong nonce or a malformed payload.
    ///
    /// # Returns
    /// Zero when markers are not being recognized.
    pub fn foreign_markers(&self) -> usize {
        self.scanner.as_ref().map_or(0, MarkerScanner::foreign)
    }

    /// Shows a carried partial character as U+FFFD once the PTY reaches end of file.
    pub fn finish(&mut self) {
        if !self.carry.take().is_empty() {
            self.parser.advance(
                &mut self.term,
                char::REPLACEMENT_CHARACTER.to_string().as_bytes(),
            );
        }
        self.parser.stop_sync(&mut self.term);
        if let Some(engine) = self.engine.as_mut() {
            engine.finish(&mut self.term, &mut self.parser);
        }
        self.dirty = true;
        self.drain_events();
    }

    /// Turns queued terminal events into PTY replies and UI notices.
    fn drain_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::PtyWrite(text) => self.replies.extend_from_slice(text.as_bytes()),
                Event::ColorRequest(index, format) => {
                    let resolver = ColorResolver {
                        palette: &self.palette,
                        overrides: self.term.colors(),
                    };
                    let reply = format(to_rgb(resolver.slot(index)));
                    self.replies.extend_from_slice(reply.as_bytes());
                }
                Event::TextAreaSizeRequest(format) => {
                    let reply = format(WindowSize {
                        num_lines: self.size.rows,
                        num_cols: self.size.columns,
                        cell_width: self.size.cell_width,
                        cell_height: self.size.cell_height,
                    });
                    self.replies.extend_from_slice(reply.as_bytes());
                }
                Event::Title(title) => self.notices.push(TerminalEvent::Title(title)),
                Event::ResetTitle => self.notices.push(TerminalEvent::ResetTitle),
                Event::Bell => self.notices.push(TerminalEvent::Bell),
                Event::ClipboardStore(_, text) => self.notices.push(TerminalEvent::Copy(text)),
                _ => {}
            }
        }
    }

    /// Takes the bytes the terminal must send back to the program, in order.
    ///
    /// # Returns
    /// Replies to device, color and size queries; empty when there are none.
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.replies)
    }

    /// Takes title, bell and clipboard notices raised by the program.
    ///
    /// # Returns
    /// The notices in arrival order.
    pub fn take_events(&mut self) -> Vec<TerminalEvent> {
        std::mem::take(&mut self.notices)
    }

    /// Reports and clears whether visible content changed since the last call.
    ///
    /// # Returns
    /// True when a redraw is needed.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Returns when buffered synchronized output must be shown even without its end marker.
    ///
    /// # Returns
    /// The deadline, or `None` when no synchronized update is pending.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Applies buffered synchronized output whose deadline has passed.
    pub fn expire_sync(&mut self) {
        if self
            .sync_deadline()
            .is_some_and(|deadline| deadline <= Instant::now())
        {
            self.parser.stop_sync(&mut self.term);
            self.dirty = true;
            self.drain_events();
        }
    }

    /// Resizes the grid, reflowing wrapped lines.
    ///
    /// # Arguments
    /// * `size` - The new grid and cell size.
    pub fn resize(&mut self, size: GridSize) {
        if size != self.size {
            self.size = size;
            self.term.resize(size);
            if let Some(engine) = self.engine.as_mut() {
                engine.spill(&mut self.term);
            }
            self.dirty = true;
        }
    }

    /// Returns the current grid size.
    ///
    /// # Returns
    /// Columns, rows and cell size.
    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Replaces the theme palette.
    ///
    /// # Arguments
    /// * `palette` - The new colors.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.dirty = true;
    }

    /// Builds what the renderer paints, with every visible link underlined.
    ///
    /// # Arguments
    /// * `hover` - The cell under the mouse while ⌘ is held; its link takes the link color.
    ///
    /// # Returns
    /// The visible rows, cursor and selection.
    pub fn snapshot(&mut self, hover: Option<ViewportPoint>) -> Snapshot {
        let hovered = hover
            .map(|point| self.grid_point(point))
            .and_then(|point| self.links.link_at(&self.term, point))
            .map(|link| (link.start, link.end));
        let marks = LinkMarks {
            visible: self.links.visible_links(&self.term),
            hovered,
        };
        snapshot::build(&self.term, &self.palette, &marks)
    }

    /// Reads the modes that change input encoding and scrolling.
    ///
    /// # Returns
    /// The current modes.
    pub fn modes(&self) -> Modes {
        let mode = *self.term.mode();
        Modes {
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            focus_reporting: mode.contains(TermMode::FOCUS_IN_OUT),
            alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
            mouse: MouseModes {
                click: mode.contains(TermMode::MOUSE_REPORT_CLICK),
                drag: mode.contains(TermMode::MOUSE_DRAG),
                motion: mode.contains(TermMode::MOUSE_MOTION),
                sgr: mode.contains(TermMode::SGR_MOUSE),
                utf8: mode.contains(TermMode::UTF8_MOUSE),
            },
        }
    }

    /// Encodes a key press for the program using the current modes.
    ///
    /// # Arguments
    /// * `key` - The key.
    /// * `modifiers` - Modifiers held with it.
    ///
    /// # Returns
    /// The bytes to write, or `None` when the key produces no input.
    pub fn encode_key(&self, key: Key, modifiers: Modifiers) -> Option<Vec<u8>> {
        let mode = *self.term.mode();
        let modes = KeyModes {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            line_feed_new_line: mode.contains(TermMode::LINE_FEED_NEW_LINE),
        };
        input::encode_key(key, modifiers, modes)
    }

    /// Encodes pasted text, bracketing it when the program asked for it.
    ///
    /// # Arguments
    /// * `text` - The clipboard text.
    ///
    /// # Returns
    /// The bytes to write.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        input::encode_paste(text, self.term.mode().contains(TermMode::BRACKETED_PASTE))
    }

    /// Records a focus change and builds the report the program asked for.
    ///
    /// # Arguments
    /// * `focused` - Whether the pane has keyboard focus.
    ///
    /// # Returns
    /// The focus report when mode 1004 is set and focus changed.
    pub fn set_focused(&mut self, focused: bool) -> Option<Vec<u8>> {
        if self.term.is_focused == focused {
            return None;
        }
        self.term.is_focused = focused;
        self.dirty = true;
        self.term
            .mode()
            .contains(TermMode::FOCUS_IN_OUT)
            .then(|| input::encode_focus(focused))
    }

    /// Scrolls the viewport through history.
    ///
    /// # Arguments
    /// * `target` - How far to scroll; positive lines move up into history.
    pub fn scroll(&mut self, target: ScrollTarget) {
        let scroll = match target {
            ScrollTarget::Lines(lines) => Scroll::Delta(lines),
            ScrollTarget::PageUp => Scroll::PageUp,
            ScrollTarget::PageDown => Scroll::PageDown,
            ScrollTarget::Top => Scroll::Top,
            ScrollTarget::Bottom => Scroll::Bottom,
        };
        self.term.scroll_display(scroll);
        self.dirty = true;
    }

    /// Converts a viewport point to a grid point.
    ///
    /// # Arguments
    /// * `point` - Row and column in the viewport.
    ///
    /// # Returns
    /// The grid point, clamped to the grid.
    fn grid_point(&self, point: ViewportPoint) -> Point {
        let rows = self.term.screen_lines().saturating_sub(1);
        let row = usize::from(point.row).min(rows);
        let column = usize::from(point.column).min(self.term.columns().saturating_sub(1));
        Point::new(
            viewport_to_line(row, self.term.grid().display_offset()),
            Column(column),
        )
    }

    /// Converts a grid point to a viewport point.
    ///
    /// # Arguments
    /// * `point` - The grid point.
    ///
    /// # Returns
    /// The viewport point, clamped to the first or last row when off screen.
    fn viewport_point(&self, point: Point) -> ViewportPoint {
        let offset = self.term.grid().display_offset();
        let rows = self.term.screen_lines();
        let row = line_to_viewport(point.line, offset, rows).unwrap_or_else(|| {
            if point.line < viewport_to_line(0, offset) {
                0
            } else {
                u16::try_from(rows.saturating_sub(1)).unwrap_or(u16::MAX)
            }
        });
        ViewportPoint {
            row,
            column: u16::try_from(point.column.0).unwrap_or(u16::MAX),
        }
    }

    /// Starts a selection at a viewport point.
    ///
    /// # Arguments
    /// * `kind` - Character, block, word or line selection.
    /// * `point` - Where the mouse went down.
    /// * `side` - Which half of the cell was hit.
    pub fn start_selection(&mut self, kind: SelectionKind, point: ViewportPoint, side: Side) {
        let kind = match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Block => SelectionType::Block,
            SelectionKind::Word => SelectionType::Semantic,
            SelectionKind::Line => SelectionType::Lines,
        };
        let point = self.grid_point(point);
        self.term.selection = Some(Selection::new(kind, point, grid_side(side)));
        self.dirty = true;
    }

    /// Moves the active end of the selection.
    ///
    /// # Arguments
    /// * `point` - The mouse position in the viewport.
    /// * `side` - Which half of the cell is under the mouse.
    pub fn extend_selection(&mut self, point: ViewportPoint, side: Side) {
        let point = self.grid_point(point);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, grid_side(side));
            self.dirty = true;
        }
    }

    /// Removes the selection.
    pub fn clear_selection(&mut self) {
        if self.term.selection.take().is_some() {
            self.dirty = true;
        }
    }

    /// Selects the whole scrollback and screen.
    pub fn select_all(&mut self) {
        let start = Point::new(self.term.topmost_line(), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, GridSide::Left);
        selection.update(end, GridSide::Right);
        self.term.selection = Some(selection);
        self.dirty = true;
    }

    /// Tells whether a non-empty selection exists.
    ///
    /// # Returns
    /// True when there is selected text.
    pub fn has_selection(&self) -> bool {
        self.term
            .selection
            .as_ref()
            .is_some_and(|selection| !selection.is_empty())
    }

    /// Returns the selected text with wrapped lines joined and no trailing newlines.
    ///
    /// # Returns
    /// The text, or `None` without a selection.
    pub fn selected_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .map(|text| text.trim_end_matches('\n').to_string())
            .filter(|text| !text.is_empty())
    }

    /// Tells the block engine that the editor is sending a command, so the shell's echo is dropped.
    ///
    /// # Arguments
    /// * `text` - The submitted text, used as the block header.
    ///
    /// # Returns
    /// False when the shell is not idle with its line editor ready; nothing should be sent then.
    pub fn submit(&mut self, text: &str) -> bool {
        let Self {
            engine,
            term,
            parser,
            ..
        } = self;
        let accepted = engine
            .as_mut()
            .is_some_and(|engine| engine.submit(text, term, parser));
        self.dirty |= accepted;
        accepted
    }

    /// Clears finished blocks, or scrollback and screen in a classic terminal, keeping the cursor line.
    pub fn clear_buffer(&mut self) {
        if let Some(engine) = self.engine.as_mut() {
            engine.clear_blocks(false);
            self.dirty = true;
            return;
        }
        if !self.term.mode().contains(TermMode::ALT_SCREEN) {
            let cursor = self.term.grid().cursor.point;
            let above = usize::try_from(cursor.line.0).unwrap_or(0);
            if above > 0 {
                Handler::scroll_up(&mut self.term, above);
                Handler::goto(&mut self.term, 0, cursor.column.0);
            }
        }
        self.term.grid_mut().clear_history();
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        self.dirty = true;
    }

    /// Finds the link under a viewport point.
    ///
    /// # Arguments
    /// * `point` - Row and column in the viewport.
    ///
    /// # Returns
    /// The link target and the cells it spans, or `None`.
    pub fn link_at(&mut self, point: ViewportPoint) -> Option<Link> {
        let grid_point = self.grid_point(point);
        let link = self.links.link_at(&self.term, grid_point)?;
        Some(Link {
            target: link.target,
            kind: link.kind,
            start: self.viewport_point(link.start),
            end: self.viewport_point(link.end),
        })
    }

    /// Returns the text of a grid line, for tests and diagnostics.
    ///
    /// # Arguments
    /// * `row` - Row counted from the top of the viewport.
    ///
    /// # Returns
    /// The row's text without trailing blanks.
    pub fn row_text(&self, row: u16) -> String {
        let line = Line(i32::from(row));
        let end = Point::new(line, self.term.last_column());
        self.term
            .bounds_to_string(Point::new(line, Column(0)), end)
            .trim_end()
            .to_string()
    }

    /// Returns how many lines the viewport is scrolled back into history.
    ///
    /// # Returns
    /// Zero when the viewport shows the live screen.
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Returns the cursor position on the screen.
    ///
    /// # Returns
    /// The cursor's row and column, ignoring scrollback.
    pub fn cursor_position(&self) -> ViewportPoint {
        let point = self.term.grid().cursor.point;
        ViewportPoint {
            row: u16::try_from(point.line.0).unwrap_or(0),
            column: u16::try_from(point.column.0).unwrap_or(u16::MAX),
        }
    }
}

/// Converts a row count to a grid offset.
///
/// # Arguments
/// * `value` - The count.
///
/// # Returns
/// The count as a signed line offset, saturated.
fn signed(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// Feeds output to a sink in slices no longer than a limit, each ending on a character boundary.
///
/// # Arguments
/// * `bytes` - Output that ends on a character boundary.
/// * `limit` - Largest slice, at least four bytes.
/// * `sink` - Receives the slices in order.
fn bounded(mut bytes: &[u8], limit: usize, mut sink: impl FnMut(&[u8])) {
    while bytes.len() > limit {
        let cut = limit - utf8::incomplete_tail(&bytes[..limit]);
        let (head, rest) = bytes.split_at(cut.max(1));
        sink(head);
        bytes = rest;
    }
    if !bytes.is_empty() {
        sink(bytes);
    }
}

/// Splits output at shell markers when they are being recognized.
///
/// # Arguments
/// * `scanner` - The marker scanner, if any.
/// * `bytes` - The output slice.
/// * `sink` - Receives each piece with the marker that ends it.
fn scan(
    scanner: &mut Option<MarkerScanner>,
    bytes: &[u8],
    mut sink: impl FnMut(&[u8], Option<ShellMarker>),
) {
    match scanner {
        Some(scanner) => scanner.split(bytes, sink),
        None => sink(bytes, None),
    }
}

/// Converts the public cell side to alacritty's.
///
/// # Arguments
/// * `side` - The side of the cell under the mouse.
///
/// # Returns
/// The grid side.
fn grid_side(side: Side) -> GridSide {
    match side {
        Side::Left => GridSide::Left,
        Side::Right => GridSide::Right,
    }
}
