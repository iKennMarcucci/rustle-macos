use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustle_core::color::Rgba;
use rustle_core::theme::Theme;
use rustle_editor::{Buffer, Editor, History, Layout, cells, width};
use rustle_shell::{
    Analysis, CommandIndex, Dialect, ShellKind, ShellMetadata, Span, SpanKind, analyze, sanitize,
};
use rustle_term::{CursorShape, CursorSnapshot, Row, SelectionSpan, TextRun, UnderlineStyle};
use unicode_segmentation::UnicodeSegmentation;

use super::paths::PathCache;

const READY_GRACE: Duration = Duration::from_millis(150);
const STARTUP_GRACE: Duration = Duration::from_secs(5);
const ITEM_CHARS: usize = 240;
const LINE_MARK: &str = " ↵ ";
const ELLIPSIS: char = '…';

pub struct EditorRows {
    pub rows: Vec<Row>,
    pub cursor: Option<CursorSnapshot>,
    pub selection: Vec<SelectionSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchItem {
    pub position: usize,
    pub text: String,
    pub highlight: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchView {
    pub query: String,
    pub cursor: usize,
    pub selection: Range<usize>,
    pub marked: Option<Range<usize>>,
    pub items: Vec<SearchItem>,
    pub selected: Option<usize>,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LintKey {
    revision: u64,
    cursor: usize,
    generation: u64,
    cwd: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Style {
    color: Rgba,
    bold: bool,
    italic: bool,
    underline: UnderlineStyle,
    underline_color: Rgba,
}

#[derive(Default)]
struct RowBuilder {
    row: Row,
    column: u16,
}

impl RowBuilder {
    /// Appends one grapheme, joining narrow cells of the same style into one run.
    ///
    /// # Arguments
    /// * `grapheme` - The grapheme; a tab is drawn as blank cells.
    /// * `style` - Its colors and decorations.
    fn push(&mut self, grapheme: &str, style: &Style) {
        let size = cells(grapheme);
        if size == 0 {
            return;
        }
        let tab = grapheme == "\t";
        let text = if tab {
            " ".repeat(size)
        } else {
            grapheme.to_string()
        };
        let wide = !tab && (size > 1 || grapheme.chars().nth(1).is_some());
        let size = u16::try_from(size).unwrap_or(u16::MAX);
        let column = self.column;
        self.column = self.column.saturating_add(size);
        if !wide
            && let Some(last) = self.row.text.last_mut()
            && !last.wide
            && last.column + last.cells == column
            && same_style(last, style)
        {
            last.text.push_str(&text);
            last.cells += size;
            return;
        }
        self.row.text.push(TextRun {
            column,
            cells: size,
            text,
            color: style.color,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            underline_color: style.underline_color,
            strikethrough: false,
            wide,
        });
    }
}

pub struct CommandLine {
    editor: Editor,
    history: History,
    kind: ShellKind,
    metadata: Option<ShellMetadata>,
    index: Option<CommandIndex>,
    generation: u64,
    paths: Arc<PathCache>,
    analysis: Option<(String, Dialect, Analysis)>,
    revision: u64,
    lint: Option<(LintKey, Vec<Range<usize>>)>,
    layout: Layout,
    queued: Option<String>,
    awaiting: bool,
    idle_since: Option<Instant>,
    started_at: Option<Instant>,
    seeded: bool,
}

impl CommandLine {
    /// Creates an empty command line for a shell.
    ///
    /// # Arguments
    /// * `kind` - The shell family, which picks the grammar.
    ///
    /// # Returns
    /// The command line, with no history and no command index yet.
    pub fn new(kind: ShellKind) -> Self {
        Self {
            editor: Editor::new(),
            history: History::new(),
            kind,
            metadata: None,
            index: None,
            generation: 0,
            paths: Arc::new(PathCache::default()),
            analysis: None,
            revision: 0,
            lint: None,
            layout: Layout::default(),
            queued: None,
            awaiting: false,
            idle_since: None,
            started_at: None,
            seeded: false,
        }
    }

    /// Returns the shell family.
    ///
    /// # Returns
    /// The kind the command line was set up for.
    pub fn kind(&self) -> ShellKind {
        self.kind
    }

    /// Switches to another shell, forgetting what the previous one reported.
    ///
    /// # Arguments
    /// * `kind` - The new shell family.
    pub fn set_kind(&mut self, kind: ShellKind) {
        self.kind = kind;
        self.reset();
    }

    /// Forgets the shell's names and any submission in flight, keeping the text and history.
    pub fn reset(&mut self) {
        self.metadata = None;
        self.index = None;
        self.generation += 1;
        self.queued = None;
        self.awaiting = false;
        self.idle_since = None;
        self.started_at = None;
    }

    /// Returns the text buffer.
    ///
    /// # Returns
    /// The text, selection and composition.
    pub fn buffer(&self) -> &Buffer {
        self.editor.buffer()
    }

    /// Returns the text buffer for editing.
    ///
    /// # Returns
    /// The mutable buffer.
    pub fn buffer_mut(&mut self) -> &mut Buffer {
        self.editor.buffer_mut()
    }

    /// Returns the buffer that takes typing: the search query while searching, else the command text.
    ///
    /// # Returns
    /// The focused buffer.
    pub fn input(&self) -> &Buffer {
        self.editor.input()
    }

    /// Returns the buffer that takes typing, for editing.
    ///
    /// # Returns
    /// The focused buffer.
    pub fn input_mut(&mut self) -> &mut Buffer {
        self.editor.input_mut()
    }

    /// Types text at the caret after dropping control characters and normalizing line breaks.
    ///
    /// # Arguments
    /// * `text` - Typed, composed or pasted text; the one-line search query gets spaces for breaks.
    pub fn insert(&mut self, text: &str) {
        let mut text = clean(text);
        if self.editor.searching() {
            text = text.replace(['\n', '\t'], " ");
        }
        if !text.is_empty() || self.input().marked().is_some() {
            self.editor.input_mut().insert(&text);
        }
    }

    /// Hands out the shell's history file the first time the shell names one.
    ///
    /// # Returns
    /// The absolute path to read, once per command line.
    pub fn history_source(&mut self) -> Option<PathBuf> {
        if self.seeded {
            return None;
        }
        let path = PathBuf::from(&self.metadata.as_ref()?.history_file);
        if !path.is_absolute() {
            return None;
        }
        self.seeded = true;
        Some(path)
    }

    /// Puts the shell's saved commands below the ones typed in this session.
    ///
    /// # Arguments
    /// * `entries` - The commands, oldest first.
    pub fn seed(&mut self, entries: Vec<String>) {
        let added = self.history.prepend(entries);
        self.editor.history_grew(added);
    }

    /// Tells whether the history search is open.
    ///
    /// # Returns
    /// True while searching.
    pub fn searching(&self) -> bool {
        self.editor.searching()
    }

    /// Opens the history search.
    pub fn open_search(&mut self) {
        self.editor.open_search(&self.history);
    }

    /// Closes the history search, leaving the command text as it was.
    pub fn close_search(&mut self) {
        self.editor.close_search();
    }

    /// Closes the history search and puts the selected match in the editor.
    ///
    /// # Returns
    /// True when a match replaced the command text.
    pub fn accept_search(&mut self) -> bool {
        self.editor.accept_search(&self.history)
    }

    /// Closes the history search and puts a given match in the editor.
    ///
    /// # Arguments
    /// * `position` - The match, zero for the newest.
    ///
    /// # Returns
    /// True when the match replaced the command text.
    pub fn accept_match(&mut self, position: usize) -> bool {
        if let Some((search, _)) = self.editor.search(&self.history) {
            search.select(position);
        }
        self.editor.accept_search(&self.history)
    }

    /// Selects the next older or newer match.
    ///
    /// # Arguments
    /// * `older` - True to step towards older entries.
    pub fn search_step(&mut self, older: bool) {
        if let Some((search, _)) = self.editor.search(&self.history) {
            if older {
                search.older();
            } else {
                search.newer();
            }
        }
    }

    /// Describes the history search for drawing: the query and a window of matches around the selected one.
    ///
    /// # Arguments
    /// * `limit` - How many matches to list.
    ///
    /// # Returns
    /// The view, or `None` when not searching.
    pub fn search_view(&mut self, limit: usize) -> Option<SearchView> {
        let history = &self.history;
        let (search, query) = self.editor.search(history)?;
        let matches = search.matches();
        let selected = search.selected();
        let limit = limit.max(1);
        let needle = query.text().to_lowercase();
        let items = matches
            .iter()
            .enumerate()
            .skip((selected + 1).saturating_sub(limit))
            .take(limit)
            .filter_map(|(position, index)| {
                let text = one_line(history.get(*index)?);
                let highlight = find(&text, &needle);
                Some(SearchItem {
                    position,
                    text,
                    highlight,
                })
            })
            .collect();
        Some(SearchView {
            query: query.text().to_string(),
            cursor: query.cursor(),
            selection: query.selection().range(),
            marked: query.marked(),
            items,
            selected: (!matches.is_empty()).then_some(selected),
            total: matches.len(),
        })
    }

    /// Moves up a line, or back through history from the first line.
    ///
    /// # Arguments
    /// * `extend` - True to extend the selection instead.
    pub fn up(&mut self, extend: bool) {
        self.editor.up(&self.history, extend);
    }

    /// Moves down a line, or forward through history from the last line.
    ///
    /// # Arguments
    /// * `extend` - True to extend the selection instead.
    pub fn down(&mut self, extend: bool) {
        self.editor.down(&self.history, extend);
    }

    /// Records metadata the shell sent.
    ///
    /// # Arguments
    /// * `metadata` - The parsed metadata.
    pub fn set_metadata(&mut self, metadata: ShellMetadata) {
        self.metadata = Some(metadata);
    }

    /// Returns the latest metadata.
    ///
    /// # Returns
    /// Aliases, functions, builtins, options and `PATH`, or `None` before the shell sent any.
    pub fn metadata(&self) -> Option<&ShellMetadata> {
        self.metadata.as_ref()
    }

    /// Returns the cached `PATH` reader shared with background scans.
    ///
    /// # Returns
    /// The cache.
    pub fn paths(&self) -> Arc<PathCache> {
        Arc::clone(&self.paths)
    }

    /// Installs a freshly built command index, which re-lints the text.
    ///
    /// # Arguments
    /// * `index` - The index.
    pub fn set_index(&mut self, index: CommandIndex) {
        self.index = Some(index);
        self.generation += 1;
    }

    /// Tells whether the shell would run the text as it stands.
    ///
    /// # Returns
    /// False while a quote, block, heredoc or continuation is open.
    pub fn complete(&mut self) -> bool {
        self.refresh_analysis();
        self.analysis
            .as_ref()
            .is_some_and(|(_, _, analysis)| analysis.complete)
    }

    /// Empties the editor and records the text in the history.
    ///
    /// # Returns
    /// The submitted text.
    pub fn take(&mut self) -> String {
        self.editor.submit(&mut self.history)
    }

    /// Puts text back after a submission could not be sent.
    ///
    /// # Arguments
    /// * `text` - The text.
    pub fn restore(&mut self, text: &str) {
        self.editor.accept(text);
    }

    /// Finds the offset a click on a cell of the last drawn rows puts the caret at.
    ///
    /// # Arguments
    /// * `row` - Editor row.
    /// * `column` - Cell boundary on that row.
    ///
    /// # Returns
    /// The byte offset.
    pub fn offset_at(&self, row: usize, column: usize) -> usize {
        self.layout.offset_at(self.buffer().text(), row, column)
    }

    /// Finds the cell where an offset is drawn in the last drawn rows.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// Editor row and column.
    pub fn locate(&self, offset: usize) -> (usize, usize) {
        self.layout.locate(self.buffer().text(), offset)
    }

    /// Counts the rows the editor takes at the last drawn width.
    ///
    /// # Returns
    /// At least one.
    pub fn row_count(&self) -> usize {
        self.layout.rows().len()
    }

    /// Builds the painted rows: highlighted text, lint marks, the composition, the caret and the selection.
    ///
    /// # Arguments
    /// * `columns` - The pane width in cells.
    /// * `theme` - The UI theme.
    /// * `cwd` - The shell's directory, for `autocd` lint.
    ///
    /// # Returns
    /// Rows, caret and selection counted from the first editor row.
    pub fn rows(&mut self, columns: u16, theme: &Theme, cwd: &str) -> EditorRows {
        self.refresh_analysis();
        self.refresh_lint(cwd);
        let buffer = self.editor.buffer();
        let text = buffer.text();
        self.layout = Layout::new(text, columns);
        let spans = self
            .analysis
            .as_ref()
            .map_or(&[][..], |(_, _, analysis)| analysis.spans.as_slice());
        let unknown = self
            .lint
            .as_ref()
            .map_or(&[][..], |(_, ranges)| ranges.as_slice());
        let marked = buffer.marked();
        let rows = self
            .layout
            .rows()
            .iter()
            .map(|range| {
                let mut builder = RowBuilder::default();
                for (index, grapheme) in text[range.clone()].grapheme_indices(true) {
                    let at = range.start + index;
                    builder.push(
                        grapheme,
                        &style_at(at, spans, unknown, marked.as_ref(), theme),
                    );
                }
                builder.row
            })
            .collect();
        let (row, column) = self.layout.locate(text, buffer.cursor());
        let cursor = (!self.editor.searching()).then_some(CursorSnapshot {
            row: cell(row),
            column: cell(column),
            cells: 1,
            shape: CursorShape::Beam,
            color: theme.accent,
            glyph: None,
        });
        let selection = buffer.selection();
        let selection = if selection.is_empty() {
            Vec::new()
        } else {
            selection_spans(text, &self.layout, selection.range())
        };
        EditorRows {
            rows,
            cursor,
            selection,
        }
    }

    /// Re-analyzes the text when it or the dialect changed.
    fn refresh_analysis(&mut self) {
        let dialect = match &self.metadata {
            Some(metadata) => Dialect::new(self.kind, metadata),
            None => Dialect::new(self.kind, &ShellMetadata::default()),
        };
        let text = self.editor.buffer().text();
        let fresh = self
            .analysis
            .as_ref()
            .is_some_and(|(cached, cached_dialect, _)| {
                cached == text && *cached_dialect == dialect
            });
        if !fresh {
            self.analysis = Some((text.to_string(), dialect, analyze(text, dialect)));
            self.revision += 1;
        }
    }

    /// Re-lints command words when the text, the caret, the index or the directory changed.
    ///
    /// # Arguments
    /// * `cwd` - The shell's directory.
    fn refresh_lint(&mut self, cwd: &str) {
        let Some(index) = &self.index else {
            self.lint = None;
            return;
        };
        let key = LintKey {
            revision: self.revision,
            cursor: self.editor.buffer().cursor(),
            generation: self.generation,
            cwd: cwd.to_string(),
        };
        if self.lint.as_ref().is_some_and(|(cached, _)| *cached == key) {
            return;
        }
        let commands = self
            .analysis
            .as_ref()
            .map_or(&[][..], |(_, _, analysis)| analysis.commands.as_slice());
        let directory = (!cwd.is_empty()).then(|| Path::new(cwd));
        let ranges = index.unknown(commands, Some(key.cursor), directory, self.paths.as_ref());
        self.lint = Some((key, ranges));
    }

    /// Tells whether a submission was sent and the shell has not started or refused it yet.
    ///
    /// # Returns
    /// True between the submission and the next start or ready marker.
    pub fn awaiting(&self) -> bool {
        self.awaiting
    }

    /// Records that a submission went to the shell.
    pub fn submitted(&mut self) {
        self.awaiting = true;
        self.idle_since = None;
    }

    /// Holds a submission until the shell's line editor is ready.
    ///
    /// # Arguments
    /// * `text` - The submitted text.
    pub fn queue(&mut self, text: String) {
        self.queued = Some(text);
        self.submitted();
    }

    /// Takes the submission held for the line editor.
    ///
    /// # Returns
    /// The text, if one is waiting.
    pub fn take_queued(&mut self) -> Option<String> {
        self.queued.take()
    }

    /// Records that the shell went idle and its line editor should be ready soon.
    pub fn went_idle(&mut self) {
        self.idle_since = Some(Instant::now());
    }

    /// Records that a command started.
    pub fn command_started(&mut self) {
        self.awaiting = false;
        self.idle_since = None;
    }

    /// Records that the shell's line editor is ready again.
    pub fn editor_ready(&mut self) {
        self.awaiting = false;
        self.idle_since = None;
    }

    /// Tells whether the shell went idle so recently that its line editor is about to be ready.
    ///
    /// # Returns
    /// True within the grace period after a command ended.
    pub fn in_grace(&self) -> bool {
        self.idle_since
            .is_some_and(|since| since.elapsed() < READY_GRACE)
    }

    /// Records that the shell process started.
    pub fn shell_started(&mut self) {
        self.started_at = Some(Instant::now());
    }

    /// Tells whether the shell started so recently that its integration may still be loading.
    ///
    /// # Returns
    /// True within the startup grace period.
    pub fn starting(&self) -> bool {
        self.started_at
            .is_some_and(|since| since.elapsed() < STARTUP_GRACE)
    }

    /// Returns how long the editor takes the keys while the shell loads its startup files.
    ///
    /// # Returns
    /// The startup grace period.
    pub fn startup_grace() -> Duration {
        STARTUP_GRACE
    }

    /// Returns how long the editor stays up while the shell's line editor is not ready.
    ///
    /// # Returns
    /// The grace period.
    pub fn grace() -> Duration {
        READY_GRACE
    }
}

/// Normalizes text for the editor: line breaks become newlines and other control characters go.
///
/// # Arguments
/// * `text` - Typed, composed or pasted text.
///
/// # Returns
/// The text with only tabs, newlines and printable characters.
pub fn clean(text: &str) -> String {
    sanitize(&text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Flattens a history entry to one short line for the search list.
///
/// # Arguments
/// * `entry` - The command.
///
/// # Returns
/// The command with line breaks shown as `↵` and long text cut with an ellipsis.
fn one_line(entry: &str) -> String {
    let flat = entry.replace('\t', " ").replace('\n', LINE_MARK);
    match flat.char_indices().nth(ITEM_CHARS) {
        Some((end, _)) => format!("{}{ELLIPSIS}", &flat[..end]),
        None => flat,
    }
}

/// Finds where a lowercase query first appears in a text, ignoring case.
///
/// # Arguments
/// * `text` - The shown text.
/// * `needle` - The lowercase query.
///
/// # Returns
/// The byte range in `text`, or `None` when empty, absent or when case folding moves offsets.
fn find(text: &str, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let start = lower.find(needle)?;
    let end = start + needle.len();
    (text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(start..end)
}

/// Converts a count to a cell coordinate.
///
/// # Arguments
/// * `value` - The count.
///
/// # Returns
/// The value, saturated at `u16::MAX`.
fn cell(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// Compares the style of a run with the style of the next cell.
///
/// # Arguments
/// * `run` - The run.
/// * `style` - The next cell's style.
///
/// # Returns
/// True when they can share a run.
fn same_style(run: &TextRun, style: &Style) -> bool {
    run.color == style.color
        && run.bold == style.bold
        && run.italic == style.italic
        && run.underline == style.underline
        && run.underline_color == style.underline_color
}

/// Picks the color, weight and slant of a highlighted span.
///
/// # Arguments
/// * `kind` - The span's role, or `None` for plain text.
/// * `theme` - The UI theme.
///
/// # Returns
/// Color, bold and italic.
fn paint(kind: Option<SpanKind>, theme: &Theme) -> (Rgba, bool, bool) {
    match kind {
        Some(SpanKind::Command | SpanKind::Function) => (theme.foreground, true, false),
        Some(SpanKind::Keyword) => (theme.foreground, false, true),
        Some(SpanKind::Option) => (theme.ansi[4], false, false),
        Some(SpanKind::String) => (theme.ansi[2], false, false),
        Some(SpanKind::Expansion) => (theme.ansi[6], false, false),
        Some(SpanKind::Assignment) => (theme.ansi[5], false, false),
        Some(SpanKind::Operator | SpanKind::Redirection | SpanKind::Heredoc) => {
            (theme.text.secondary, false, false)
        }
        Some(SpanKind::Comment) => (theme.text.tertiary, false, true),
        Some(SpanKind::Argument) | None => (theme.foreground, false, false),
    }
}

/// Styles the grapheme at an offset.
///
/// # Arguments
/// * `at` - Byte offset.
/// * `spans` - Highlight spans, ordered and disjoint.
/// * `unknown` - Command words the shell would not find.
/// * `marked` - The input method's composition.
/// * `theme` - The UI theme.
///
/// # Returns
/// The cell style.
fn style_at(
    at: usize,
    spans: &[Span],
    unknown: &[Range<usize>],
    marked: Option<&Range<usize>>,
    theme: &Theme,
) -> Style {
    let index = spans.partition_point(|span| span.range.end <= at);
    let kind = spans
        .get(index)
        .filter(|span| span.range.start <= at)
        .map(|span| span.kind);
    let (color, bold, italic) = paint(kind, theme);
    let (underline, underline_color) = if marked.is_some_and(|range| range.contains(&at)) {
        (UnderlineStyle::Single, theme.accent)
    } else if unknown.iter().any(|range| range.contains(&at)) {
        (UnderlineStyle::Curly, theme.lint_error)
    } else {
        (UnderlineStyle::None, color)
    };
    Style {
        color,
        bold,
        italic,
        underline,
        underline_color,
    }
}

/// Highlights the selected cells of each row, plus one cell for a selected line break.
///
/// # Arguments
/// * `text` - The text.
/// * `layout` - Its rows.
/// * `selected` - The selected bytes.
///
/// # Returns
/// One span per row that holds part of the selection.
fn selection_spans(text: &str, layout: &Layout, selected: Range<usize>) -> Vec<SelectionSpan> {
    layout
        .rows()
        .iter()
        .enumerate()
        .filter_map(|(row, range)| {
            if selected.end < range.start || selected.start > range.end {
                return None;
            }
            let first = selected.start.clamp(range.start, range.end);
            let last = selected.end.clamp(range.start, range.end);
            let line_break = text.as_bytes().get(range.end) == Some(&b'\n');
            let extra = usize::from(line_break && selected.end > range.end);
            let cells = width(&text[first..last]) + extra;
            (cells > 0).then(|| SelectionSpan {
                row: cell(row),
                column: cell(width(&text[range.start..first])),
                cells: cell(cells),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustle_core::theme::Appearance;
    use rustle_editor::Motion;
    use rustle_shell::PathScanner;

    struct Names(&'static [&'static str]);

    impl PathScanner for Names {
        fn executables(&self, _directory: &Path) -> Vec<String> {
            self.0.iter().map(|name| name.to_string()).collect()
        }

        fn is_directory(&self, _path: &Path) -> bool {
            false
        }
    }

    fn line(kind: ShellKind, text: &str) -> CommandLine {
        let mut command = CommandLine::new(kind);
        command.insert(text);
        command
    }

    fn texts(rows: &EditorRows) -> Vec<String> {
        rows.rows
            .iter()
            .map(|row| row.text.iter().map(|run| run.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn input_is_cleaned_and_completeness_follows_the_shell() {
        let mut command = line(ShellKind::Zsh, "echo 'a\r\nb\x1b[0m");
        assert_eq!(command.buffer().text(), "echo 'a\nb[0m");
        assert!(!command.complete());
        command.insert("'");
        assert!(command.complete());
        assert_eq!(command.take(), "echo 'a\nb[0m'");
        assert!(command.buffer().is_empty());
        assert!(line(ShellKind::Zsh, "{ echo hi }").complete());
        assert!(!line(ShellKind::Bash, "{ echo hi }").complete());
    }

    #[test]
    fn rows_paint_roles_lint_and_the_caret() {
        let theme = Theme::builtin(Appearance::Dark);
        let mut command = line(ShellKind::Zsh, "gti -v 'x' && ls\tok");
        command.set_metadata(ShellMetadata {
            path: "/bin".to_string(),
            ..ShellMetadata::default()
        });
        let metadata = command.metadata().cloned().unwrap_or_default();
        command.set_index(CommandIndex::new(&metadata, &Names(&["ls"])));
        command.buffer_mut().set_cursor(0, false);
        let rows = command.rows(80, &theme, "");
        assert_eq!(texts(&rows), vec!["gti -v 'x' && ls    ok"]);
        let runs = &rows.rows[0].text;
        assert_eq!(runs[0].text, "gti");
        assert!(runs[0].bold);
        assert_eq!(runs[0].underline, UnderlineStyle::None);
        assert!(
            runs.iter()
                .any(|run| run.text == "-v" && run.color == theme.ansi[4])
        );
        assert!(
            runs.iter()
                .any(|run| run.text == "'x'" && run.color == theme.ansi[2])
        );
        let end = command.buffer().text().len();
        command.buffer_mut().set_cursor(end, false);
        let rows = command.rows(80, &theme, "");
        let first = &rows.rows[0].text[0];
        assert_eq!(
            (first.text.as_str(), first.underline),
            ("gti", UnderlineStyle::Curly)
        );
        assert_eq!(first.underline_color, theme.lint_error);
        assert!(
            rows.rows[0]
                .text
                .iter()
                .all(|run| run.text != "ls" || run.underline == UnderlineStyle::None)
        );
        let cursor = rows.cursor.unwrap();
        assert_eq!(
            (cursor.row, cursor.column, cursor.shape),
            (0, 22, CursorShape::Beam)
        );
    }

    #[test]
    fn wide_text_wraps_and_selection_covers_line_breaks() {
        let theme = Theme::builtin(Appearance::Light);
        let mut command = line(ShellKind::Bash, "echo 日本\nab");
        let rows = command.rows(7, &theme, "");
        assert_eq!(texts(&rows), vec!["echo 日", "本", "ab"]);
        assert!(
            rows.rows[0]
                .text
                .iter()
                .any(|run| run.text == "日" && run.wide)
        );
        command.buffer_mut().set_cursor(5, false);
        let end = command.buffer().text().len() - 1;
        command.buffer_mut().set_cursor(end, true);
        let rows = command.rows(7, &theme, "");
        let spans: Vec<(u16, u16, u16)> = rows
            .selection
            .iter()
            .map(|span| (span.row, span.column, span.cells))
            .collect();
        assert_eq!(spans, vec![(0, 5, 2), (1, 0, 3), (2, 0, 1)]);
        assert_eq!(command.locate(command.buffer().cursor()), (2, 1));
        assert_eq!(command.offset_at(1, 9), "echo 日本".len());
        assert_eq!(command.row_count(), 3);
    }

    #[test]
    fn submissions_wait_for_the_line_editor_within_the_grace_period() {
        let mut command = CommandLine::new(ShellKind::Zsh);
        command.went_idle();
        assert!(command.in_grace());
        command.queue("ls".to_string());
        assert!(command.awaiting());
        assert!(!command.in_grace());
        command.editor_ready();
        assert!(!command.awaiting());
        assert_eq!(command.take_queued().as_deref(), Some("ls"));
        assert_eq!(command.take_queued(), None);
        command.submitted();
        command.command_started();
        assert!(!command.awaiting());
        command.went_idle();
        command.editor_ready();
        assert!(!command.awaiting() && !command.in_grace());
        assert!(!command.starting());
        command.shell_started();
        assert!(command.starting());
        command.reset();
        assert!(!command.starting());
    }

    #[test]
    fn the_shell_history_file_is_read_once_and_goes_below_the_session() {
        let mut command = line(ShellKind::Zsh, "make");
        command.take();
        assert_eq!(command.history_source(), None);
        command.set_metadata(ShellMetadata {
            history_file: "relative/.zsh_history".to_string(),
            ..ShellMetadata::default()
        });
        assert_eq!(command.history_source(), None);
        command.set_metadata(ShellMetadata {
            history_file: "/home/me/.zsh_history".to_string(),
            ..ShellMetadata::default()
        });
        assert_eq!(
            command.history_source(),
            Some(PathBuf::from("/home/me/.zsh_history"))
        );
        command.reset();
        command.set_metadata(ShellMetadata {
            history_file: "/home/me/.zsh_history".to_string(),
            ..ShellMetadata::default()
        });
        assert_eq!(command.history_source(), None);
        command.seed(vec!["git status".to_string(), "ls".to_string()]);
        command.up(false);
        assert_eq!(command.buffer().text(), "make");
        command.up(false);
        assert_eq!(command.buffer().text(), "ls");
    }

    #[test]
    fn the_search_lists_one_line_matches_around_the_selection() {
        let theme = Theme::builtin(Appearance::Dark);
        let mut command = line(ShellKind::Zsh, "draft");
        command.seed(
            [
                "Git log",
                "for a in 1\ndo git add $a\ndone",
                "ls",
                "git status",
            ]
            .map(String::from)
            .to_vec(),
        );
        assert_eq!(command.search_view(3), None);
        command.open_search();
        assert!(command.searching());
        assert!(command.rows(80, &theme, "").cursor.is_none());
        command.insert("GIT\nx");
        let view = command.search_view(2).unwrap();
        assert_eq!(view.query, "GIT x");
        assert_eq!((view.total, view.selected), (0, None));
        command.input_mut().delete(Motion::Left);
        command.input_mut().delete(Motion::Left);
        let view = command.search_view(2).unwrap();
        assert_eq!((view.total, view.selected, view.cursor), (3, Some(0), 3));
        let items: Vec<(usize, &str, Option<Range<usize>>)> = view
            .items
            .iter()
            .map(|item| (item.position, item.text.as_str(), item.highlight.clone()))
            .collect();
        assert_eq!(
            items,
            vec![
                (0, "git status", Some(0..3)),
                (1, "for a in 1 ↵ do git add $a ↵ done", Some(18..21)),
            ]
        );
        command.search_step(true);
        command.search_step(true);
        let view = command.search_view(2).unwrap();
        assert_eq!(view.selected, Some(2));
        assert_eq!(
            view.items
                .iter()
                .map(|item| item.position)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        command.search_step(false);
        assert!(command.accept_search());
        assert!(!command.searching());
        assert_eq!(command.buffer().text(), "for a in 1\ndo git add $a\ndone");
        command.open_search();
        assert!(command.accept_match(3));
        assert_eq!(command.buffer().text(), "Git log");
        command.open_search();
        command.close_search();
        assert_eq!(command.buffer().text(), "Git log");
        assert_eq!(one_line(&"x".repeat(300)).chars().count(), ITEM_CHARS + 1);
        assert_eq!(find("İstanbul", "i"), None);
        assert_eq!(find("abc", ""), None);
    }
}
