use std::time::{Duration, Instant, SystemTime};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{
    Attr, ClearMode, Handler, NamedPrivateMode, PrivateMode, Processor, StdSyncHandler,
};
use rustle_core::shell::{MarkerKind, ShellMarker};

use crate::frozen::{self, FrozenLine};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Command,
    Background,
    Process,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockInfo {
    pub id: BlockId,
    pub kind: BlockKind,
    pub command: String,
    pub cwd: String,
    pub exit: Option<i32>,
    pub started: SystemTime,
    pub duration: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub info: BlockInfo,
    pub lines: Vec<FrozenLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Idle,
    Running,
}

pub(crate) const UNBOUNDED_HISTORY: usize = usize::MAX / 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub spill_at: usize,
    pub keep: usize,
    pub chunk: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        spill_at: 3_000,
        keep: 2_000,
        chunk: 1_000,
    };
}

struct Running {
    info: BlockInfo,
    clock: Instant,
    spilled: Vec<FrozenLine>,
    discard: bool,
}

pub(crate) struct BlockEngine {
    phase: Phase,
    blocks: Vec<Block>,
    running: Option<Running>,
    pending: Vec<FrozenLine>,
    cwd: String,
    editing: bool,
    submitted: Option<String>,
    next_id: u64,
    revision: u64,
    limits: Limits,
    restored: u64,
}

type Parser = Processor<StdSyncHandler>;

impl BlockEngine {
    /// Creates an engine driven by shell integration markers.
    ///
    /// # Arguments
    /// * `limits` - Live history bounds.
    ///
    /// # Returns
    /// The engine, waiting for the integration's ready marker.
    pub fn integrated(limits: Limits) -> Self {
        Self {
            phase: Phase::Starting,
            blocks: Vec::new(),
            running: None,
            pending: Vec::new(),
            cwd: String::new(),
            editing: false,
            submitted: None,
            next_id: 1,
            revision: 0,
            limits,
            restored: 0,
        }
    }

    /// Creates an idle engine that shows stored blocks as finished ones.
    ///
    /// # Arguments
    /// * `blocks` - The blocks, oldest first.
    /// * `limits` - Live history bounds.
    ///
    /// # Returns
    /// The engine, with nothing running.
    pub fn stored(blocks: Vec<Block>, limits: Limits) -> Self {
        let mut engine = Self::integrated(limits);
        engine.phase = Phase::Idle;
        for mut block in blocks {
            block.info.id = BlockId(engine.next_id);
            engine.next_id += 1;
            engine.blocks.push(block);
        }
        engine.revision += 1;
        engine
    }

    /// Creates an engine whose single block lasts as long as the process.
    ///
    /// # Arguments
    /// * `title` - The block header, such as a job step or an SSH host.
    /// * `cwd` - The process's working directory.
    /// * `limits` - Live history bounds.
    ///
    /// # Returns
    /// The engine, already running the block.
    pub fn process(title: &str, cwd: &str, limits: Limits) -> Self {
        let mut engine = Self::integrated(limits);
        engine.cwd = cwd.to_string();
        engine.begin(BlockKind::Process, title.to_string());
        engine
    }

    /// Returns the lifecycle phase.
    ///
    /// # Returns
    /// Starting, idle or running.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Returns the finished blocks, oldest first.
    ///
    /// # Returns
    /// The blocks.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Returns the block whose output is in the live grid.
    ///
    /// # Returns
    /// Its header and the lines already moved out of the grid, or `None` when idle.
    pub fn running(&self) -> Option<(&BlockInfo, &[FrozenLine])> {
        self.running
            .as_ref()
            .map(|running| (&running.info, running.spilled.as_slice()))
    }

    /// Returns the working directory the shell last reported.
    ///
    /// # Returns
    /// The path, empty before the first report.
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// Returns a counter that changes whenever blocks are added, removed or finished.
    ///
    /// # Returns
    /// The revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Tells whether the shell is waiting at its prompt with the input rows at the top of the grid.
    ///
    /// # Returns
    /// True between the editor-ready marker and the next command.
    pub fn editing(&self) -> bool {
        self.phase == Phase::Idle && self.editing
    }

    /// Returns the live history bounds.
    ///
    /// # Returns
    /// The limits.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Replaces the live history bounds.
    ///
    /// # Arguments
    /// * `limits` - The new bounds.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Applies a marker at its exact position in the output.
    ///
    /// # Arguments
    /// * `marker` - The marker.
    /// * `term` - The terminal, already fed every byte before the marker.
    /// * `parser` - The parser, flushed when it buffers synchronized output.
    pub fn apply<T: EventListener>(
        &mut self,
        marker: &ShellMarker,
        term: &mut Term<T>,
        parser: &mut Parser,
    ) {
        match marker.kind {
            MarkerKind::Ready => self.ready(term, parser),
            MarkerKind::State => self.cwd = marker.text(),
            MarkerKind::EditorReady => self.editor_ready(term, parser),
            MarkerKind::CommandStart => self.command_start(marker.text(), term, parser),
            MarkerKind::LateStart => self.late_start(marker.text(), term, parser),
            MarkerKind::CommandEnd => {
                if self.phase == Phase::Running {
                    self.end(marker.exit_code(), term, parser);
                }
            }
            MarkerKind::Clear => self.clear_blocks(true),
            MarkerKind::Metadata => {}
        }
    }

    /// Records a command the editor is about to send: output above the cursor becomes a background block.
    ///
    /// # Arguments
    /// * `text` - The submitted text, used as the next block's header.
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    ///
    /// # Returns
    /// False unless the shell is idle with its line editor ready.
    pub fn submit<T: EventListener>(
        &mut self,
        text: &str,
        term: &mut Term<T>,
        parser: &mut Parser,
    ) -> bool {
        if self.phase != Phase::Idle || !self.editing {
            return false;
        }
        let lines = take_above_cursor(term, parser);
        self.pending.extend(lines);
        self.push_background();
        self.submitted = Some(text.to_string());
        self.editing = false;
        self.revision += 1;
        true
    }

    /// Starts another process-lifetime block once the previous one finished.
    ///
    /// # Arguments
    /// * `title` - The block header.
    /// * `cwd` - The folder shown with it.
    ///
    /// # Returns
    /// False when a block is still running.
    pub fn begin_process(&mut self, title: &str, cwd: &str) -> bool {
        if self.phase != Phase::Idle {
            return false;
        }
        self.cwd = cwd.to_string();
        self.begin(BlockKind::Process, title.to_string());
        true
    }

    /// Finishes the running block when the program's output ends.
    ///
    /// # Arguments
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    pub fn finish<T: EventListener>(&mut self, term: &mut Term<T>, parser: &mut Parser) {
        if self.phase == Phase::Running {
            self.end(None, term, parser);
        }
    }

    /// Records the exit status of a process-lifetime block finished at end of output.
    ///
    /// # Arguments
    /// * `code` - The process's exit status.
    pub fn process_exited(&mut self, code: i32) {
        if let Some(block) = self.blocks.last_mut()
            && block.info.kind == BlockKind::Process
            && block.info.exit.is_none()
        {
            block.info.exit = Some(code);
            self.revision += 1;
        }
    }

    /// Shows blocks from an earlier session above everything this engine records.
    ///
    /// # Arguments
    /// * `blocks` - The earlier blocks, oldest first; they get fresh ids.
    ///
    /// # Returns
    /// False, and nothing changes, once a block has started or finished.
    pub fn restore(&mut self, blocks: Vec<Block>) -> bool {
        if !self.blocks.is_empty() || self.running.is_some() {
            return false;
        }
        for mut block in blocks {
            block.info.id = BlockId(self.next_id);
            self.next_id += 1;
            self.blocks.push(block);
        }
        self.restored = self.next_id - 1;
        self.revision += 1;
        true
    }

    /// Tells whether a block came from an earlier session.
    ///
    /// # Arguments
    /// * `id` - The block.
    ///
    /// # Returns
    /// True for restored blocks.
    pub fn is_restored(&self, id: BlockId) -> bool {
        id.0 <= self.restored
    }

    /// Removes finished blocks, keeping the running one.
    ///
    /// # Arguments
    /// * `from_shell` - True for the `clear` command, whose own block is dropped when it ends.
    pub fn clear_blocks(&mut self, from_shell: bool) {
        self.blocks.clear();
        self.pending.clear();
        if from_shell && let Some(running) = self.running.as_mut() {
            running.discard = true;
        }
        self.revision += 1;
    }

    /// Moves the oldest complete history lines out of the grid once history passes the threshold.
    ///
    /// # Arguments
    /// * `term` - The terminal.
    pub fn spill<T>(&mut self, term: &mut Term<T>) {
        let history = term.grid().history_size();
        if history < self.limits.spill_at {
            return;
        }
        let top = -offset(history);
        let wanted = history - self.limits.keep;
        let required = history + 1 - self.limits.spill_at;
        let count = (required..=wanted)
            .rev()
            .find(|&count| !frozen::wraps(term, Line(top + offset(count) - 1)))
            .unwrap_or(wanted);
        let lines = frozen::freeze(term, Line(top), Line(top + offset(count) - 1));
        self.target().extend(lines);
        let grid = term.grid_mut();
        grid.update_history(history - count);
        grid.update_history(UNBOUNDED_HISTORY);
    }

    /// Handles the integration's ready marker: startup output becomes a background block.
    ///
    /// # Arguments
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    fn ready<T: EventListener>(&mut self, term: &mut Term<T>, parser: &mut Parser) {
        if self.phase != Phase::Starting {
            return;
        }
        let lines = take_all(term, parser);
        self.pending.extend(lines);
        self.push_background();
        self.phase = Phase::Idle;
        self.editing = false;
    }

    /// Handles the editor-ready marker: output above the prompt becomes a background block.
    ///
    /// # Arguments
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    fn editor_ready<T: EventListener>(&mut self, term: &mut Term<T>, parser: &mut Parser) {
        if self.submitted.take().is_some() && self.phase == Phase::Idle {
            take_above_cursor(term, parser);
            self.editing = true;
            return;
        }
        match self.phase {
            Phase::Starting => self.ready(term, parser),
            Phase::Running => {
                let lines = take_above_cursor(term, parser);
                self.complete(None, lines);
                self.phase = Phase::Idle;
                self.editing = true;
                return;
            }
            Phase::Idle => {}
        }
        if self.editing {
            if blank_above_cursor(term) {
                take_above_cursor(term, parser);
            }
            return;
        }
        let lines = take_above_cursor(term, parser);
        self.pending.extend(lines);
        self.push_background();
        self.editing = true;
    }

    /// Handles the command-start marker: the input rows are discarded and a block starts.
    ///
    /// # Arguments
    /// * `command` - The command text.
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    fn command_start<T: EventListener>(
        &mut self,
        command: String,
        term: &mut Term<T>,
        parser: &mut Parser,
    ) {
        match self.phase {
            Phase::Starting => self.ready(term, parser),
            Phase::Running => self.end(None, term, parser),
            Phase::Idle => {}
        }
        let mut above = take_above_cursor(term, parser);
        let command = match self.submitted.take() {
            Some(text) => {
                above.clear();
                text
            }
            None => {
                let echo = echo_lines(above.iter().rev(), &command);
                above.truncate(above.len() - echo);
                command
            }
        };
        self.pending.extend(above);
        clear_grid(term);
        self.push_background();
        self.begin(BlockKind::Command, command);
    }

    /// Handles a command the shell reports only after it ran: its output is already on screen.
    ///
    /// # Arguments
    /// * `command` - The command text.
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    fn late_start<T: EventListener>(
        &mut self,
        command: String,
        term: &mut Term<T>,
        parser: &mut Parser,
    ) {
        match self.phase {
            Phase::Starting => self.ready(term, parser),
            Phase::Running => self.end(None, term, parser),
            Phase::Idle => {}
        }
        let command = self.submitted.take().unwrap_or(command);
        let mut output = std::mem::take(&mut self.pending);
        output.extend(take_all(term, parser));
        let echo = echo_lines(output.iter(), &command);
        output.drain(..echo);
        self.begin(BlockKind::Command, command);
        if let Some(running) = self.running.as_mut() {
            running.spilled = output;
        }
    }

    /// Ends the running block with all live output.
    ///
    /// # Arguments
    /// * `exit` - The exit status, when known.
    /// * `term` - The terminal.
    /// * `parser` - The parser.
    fn end<T: EventListener>(
        &mut self,
        exit: Option<i32>,
        term: &mut Term<T>,
        parser: &mut Parser,
    ) {
        flush_sync(term, parser);
        reset_modes(term);
        let lines = take_all(term, parser);
        self.complete(exit, lines);
        self.phase = Phase::Idle;
        self.editing = false;
    }

    /// Starts a block.
    ///
    /// # Arguments
    /// * `kind` - Command or process block.
    /// * `command` - The header text.
    fn begin(&mut self, kind: BlockKind, command: String) {
        let info = self.info(kind, command);
        self.running = Some(Running {
            info,
            clock: Instant::now(),
            spilled: Vec::new(),
            discard: false,
        });
        self.phase = Phase::Running;
        self.editing = false;
        self.revision += 1;
    }

    /// Stores the running block as finished.
    ///
    /// # Arguments
    /// * `exit` - The exit status, when known.
    /// * `lines` - Output still in the grid.
    fn complete(&mut self, exit: Option<i32>, lines: Vec<FrozenLine>) {
        let Some(running) = self.running.take() else {
            return;
        };
        let mut output = running.spilled;
        output.extend(lines);
        frozen::trim_trailing_empty(&mut output);
        let mut info = running.info;
        info.exit = exit;
        info.duration = Some(running.clock.elapsed());
        if !running.discard {
            self.blocks.push(Block {
                info,
                lines: output,
            });
        }
        self.revision += 1;
    }

    /// Stores pending idle output as a background block when it has content.
    fn push_background(&mut self) {
        let mut lines = std::mem::take(&mut self.pending);
        frozen::trim_trailing_empty(&mut lines);
        let first = lines.iter().position(|line| !line.is_empty());
        let Some(first) = first else {
            return;
        };
        lines.drain(..first);
        let mut info = self.info(BlockKind::Background, String::new());
        info.duration = Some(Duration::ZERO);
        self.blocks.push(Block { info, lines });
        self.revision += 1;
    }

    /// Builds a header for a new block.
    ///
    /// # Arguments
    /// * `kind` - The block kind.
    /// * `command` - The header text.
    ///
    /// # Returns
    /// The header with a fresh id, the current directory and the start time.
    fn info(&mut self, kind: BlockKind, command: String) -> BlockInfo {
        let id = BlockId(self.next_id);
        self.next_id += 1;
        BlockInfo {
            id,
            kind,
            command,
            cwd: self.cwd.clone(),
            exit: None,
            started: SystemTime::now(),
            duration: None,
        }
    }

    /// Picks where spilled lines go.
    ///
    /// # Returns
    /// The running block's lines, or pending idle output.
    fn target(&mut self) -> &mut Vec<FrozenLine> {
        match self.running.as_mut() {
            Some(running) => &mut running.spilled,
            None => &mut self.pending,
        }
    }
}

/// Counts the lines, from one end of the input area, that hold the shell's echo of a command.
///
/// # Arguments
/// * `lines` - The lines, starting at the end where the echo is.
/// * `command` - The command text.
///
/// # Returns
/// How many lines to drop; stops once the echo covers the whole command.
fn echo_lines<'a>(lines: impl Iterator<Item = &'a FrozenLine>, command: &str) -> usize {
    let needed = significant(command);
    let mut covered = 0;
    let mut count = 0;
    for line in lines {
        if covered >= needed || !echoes(line.text(), command) {
            break;
        }
        covered += significant(line.text());
        count += 1;
    }
    count
}

/// Counts the characters that survive the shell's reformatting of a command line.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// Characters other than whitespace and `;`.
fn significant(text: &str) -> usize {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != ';')
        .count()
}

/// Tells whether a line left in the input area is the shell's echo of the command.
///
/// # Arguments
/// * `line` - The line's text.
/// * `command` - The command the shell reported.
///
/// # Returns
/// True for parts of the command, also behind a one or two symbol prompt such as `❯`.
fn echoes(line: &str, command: &str) -> bool {
    let unprompted = line
        .split_once(' ')
        .filter(|(prompt, _)| bare_prompt(prompt))
        .map_or(line, |(_, rest)| rest);
    command.contains(line) || (!unprompted.trim().is_empty() && command.contains(unprompted))
}

/// Tells whether text is nothing but a one or two symbol prompt such as `❯`, or nothing at all.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// True for empty text and short runs of symbols.
fn bare_prompt(text: &str) -> bool {
    let text = text.trim();
    text.chars().count() <= 2 && !text.chars().any(char::is_alphanumeric)
}

/// Converts a line count to a grid offset.
///
/// # Arguments
/// * `count` - Number of lines.
///
/// # Returns
/// The count as a signed offset.
fn offset(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// Applies buffered synchronized output so markers see every byte before them.
///
/// # Arguments
/// * `term` - The terminal.
/// * `parser` - The parser.
fn flush_sync<T: EventListener>(term: &mut Term<T>, parser: &mut Parser) {
    if parser.sync_timeout().sync_timeout().is_some() {
        parser.stop_sync(term);
    }
}

/// Leaves the alternate screen and turns off modes a finished program may have left on.
///
/// # Arguments
/// * `term` - The terminal.
fn reset_modes<T: EventListener>(term: &mut Term<T>) {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        term.unset_private_mode(PrivateMode::Named(
            NamedPrivateMode::SwapScreenAndSetRestoreCursor,
        ));
    }
    for mode in [
        NamedPrivateMode::ReportMouseClicks,
        NamedPrivateMode::ReportCellMouseMotion,
        NamedPrivateMode::ReportAllMouseMotion,
        NamedPrivateMode::SgrMouse,
        NamedPrivateMode::Utf8Mouse,
        NamedPrivateMode::ReportFocusInOut,
        NamedPrivateMode::CursorKeys,
    ] {
        term.unset_private_mode(PrivateMode::Named(mode));
    }
    term.set_private_mode(PrivateMode::Named(NamedPrivateMode::ShowCursor));
    term.unset_keypad_application_mode();
    term.pop_keyboard_modes(u16::MAX);
    term.terminal_attribute(Attr::Reset);
    term.set_scrolling_region(1, None);
}

/// Empties screen and history and homes the cursor.
///
/// # Arguments
/// * `term` - The terminal.
fn clear_grid<T: EventListener>(term: &mut Term<T>) {
    term.clear_screen(ClearMode::All);
    term.clear_screen(ClearMode::Saved);
    term.goto(0, 0);
    term.selection = None;
    term.scroll_display(Scroll::Bottom);
}

/// Freezes history and screen, then clears the grid.
///
/// # Arguments
/// * `term` - The terminal.
/// * `parser` - The parser.
///
/// # Returns
/// The logical lines, without trailing empty ones.
fn take_all<T: EventListener>(term: &mut Term<T>, parser: &mut Parser) -> Vec<FrozenLine> {
    flush_sync(term, parser);
    let history = offset(term.grid().history_size());
    let bottom = offset(term.screen_lines()) - 1;
    let mut lines = frozen::freeze(term, Line(-history), Line(bottom));
    frozen::trim_trailing_empty(&mut lines);
    clear_grid(term);
    lines
}

/// Tells whether history and the rows above the cursor hold nothing but bare prompts.
///
/// # Arguments
/// * `term` - The terminal.
///
/// # Returns
/// True when they are blank or bare prompts.
fn blank_above_cursor<T>(term: &Term<T>) -> bool {
    let history = offset(term.grid().history_size());
    let row = term.grid().cursor.point.line.0;
    history + row <= 0
        || frozen::freeze(term, Line(-history), Line(row - 1))
            .iter()
            .all(|line| bare_prompt(line.text()))
}

/// Freezes history and the rows above the cursor, then scrolls them away so the cursor row is first.
///
/// # Arguments
/// * `term` - The terminal.
/// * `parser` - The parser.
///
/// # Returns
/// The logical lines above the cursor.
fn take_above_cursor<T: EventListener>(term: &mut Term<T>, parser: &mut Parser) -> Vec<FrozenLine> {
    flush_sync(term, parser);
    let history = offset(term.grid().history_size());
    let row = term.grid().cursor.point.line.0.max(0);
    if history == 0 && row == 0 {
        return Vec::new();
    }
    let lines = frozen::freeze(term, Line(-history), Line(row - 1));
    if row > 0 {
        term.scroll_up(usize::try_from(row).unwrap_or(0));
        term.grid_mut().cursor.point.line = Line(0);
    }
    term.grid_mut().clear_history();
    term.selection = None;
    term.scroll_display(Scroll::Bottom);
    lines
}
