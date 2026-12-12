use std::ops::Range;
use std::sync::Arc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use crate::links::{LinkKind, text_urls};
use crate::wrap;

const PRESENTATION: Flags = Flags::INVERSE
    .union(Flags::BOLD)
    .union(Flags::ITALIC)
    .union(Flags::DIM)
    .union(Flags::HIDDEN)
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);
const DECORATIONS: Flags = Flags::INVERSE
    .union(Flags::ALL_UNDERLINES)
    .union(Flags::STRIKEOUT);
const SPACERS: Flags = Flags::WIDE_CHAR_SPACER.union(Flags::LEADING_WIDE_CHAR_SPACER);

pub(crate) const PLAIN: Style = Style {
    fg: Color::Named(NamedColor::Foreground),
    bg: Color::Named(NamedColor::Background),
    flags: Flags::empty(),
    underline: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Style {
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
    pub underline: Option<Color>,
}

impl Style {
    /// Extracts the presentation attributes of a cell, dropping layout flags.
    ///
    /// # Arguments
    /// * `cell` - The grid cell.
    ///
    /// # Returns
    /// Colors, attributes and underline color.
    fn of(cell: &Cell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags & PRESENTATION,
            underline: cell.underline_color(),
        }
    }

    /// Tells whether a space in this style is invisible.
    ///
    /// # Returns
    /// True without a background or decorations.
    fn blank(&self) -> bool {
        self.bg == Color::Named(NamedColor::Background) && !self.flags.intersects(DECORATIONS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StyleRun {
    pub chars: u32,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkRun {
    pub start: u32,
    pub end: u32,
    pub uri: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenLink {
    pub target: String,
    pub kind: LinkKind,
    pub chars: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrozenLine {
    pub(crate) text: String,
    pub(crate) runs: Vec<StyleRun>,
    pub(crate) links: Vec<LinkRun>,
    pub(crate) broken: bool,
    pub(crate) cells: u32,
    pub(crate) wide: bool,
}

impl FrozenLine {
    /// Builds a dimmed italic line that Rustle writes into a block itself.
    ///
    /// # Arguments
    /// * `text` - The line's text, on one line.
    ///
    /// # Returns
    /// The line.
    pub fn notice(text: &str) -> Self {
        let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        let style = Style {
            flags: Flags::DIM.union(Flags::ITALIC),
            ..PLAIN
        };
        Self {
            text: text.to_string(),
            runs: vec![StyleRun { chars, style }],
            ..Self::default()
        }
        .measured()
    }

    /// Returns the line's characters without trailing blanks.
    ///
    /// # Returns
    /// The text, including zero-width marks after their base character.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Tells whether the line was cut before its end and continues in the next line.
    ///
    /// # Returns
    /// True for the first part of a logical line longer than the live history.
    pub fn continues(&self) -> bool {
        self.broken
    }

    /// Tells whether the line has no visible content.
    ///
    /// # Returns
    /// True for an empty line.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Returns the target of a hyperlink at a character index.
    ///
    /// # Arguments
    /// * `index` - Character index in the line.
    ///
    /// # Returns
    /// The OSC 8 URI, or `None`.
    pub fn hyperlink_at(&self, index: usize) -> Option<&str> {
        let index = u32::try_from(index).ok()?;
        self.links
            .iter()
            .find(|link| link.start <= index && index < link.end)
            .map(|link| &*link.uri)
    }

    /// Lists the links of the line: OSC 8 hyperlinks, then URLs written outside them.
    ///
    /// # Returns
    /// The hyperlinks, then the URLs.
    pub fn links(&self) -> Vec<FrozenLink> {
        let range = |link: &LinkRun| {
            usize::try_from(link.start).unwrap_or(usize::MAX)
                ..usize::try_from(link.end).unwrap_or(usize::MAX)
        };
        let mut links: Vec<FrozenLink> = self
            .links
            .iter()
            .map(|link| FrozenLink {
                target: link.uri.to_string(),
                kind: LinkKind::Hyperlink,
                chars: range(link),
            })
            .collect();
        for (chars, url) in text_urls(&self.text) {
            let overlaps = self
                .links
                .iter()
                .map(range)
                .any(|link| link.start < chars.end && chars.start < link.end);
            if !overlaps {
                links.push(FrozenLink {
                    target: url.to_string(),
                    kind: LinkKind::Url,
                    chars,
                });
            }
        }
        links
    }

    /// Finds the link holding a character.
    ///
    /// # Arguments
    /// * `index` - The character index.
    ///
    /// # Returns
    /// The link, or `None`.
    pub fn link_at(&self, index: usize) -> Option<FrozenLink> {
        self.links()
            .into_iter()
            .find(|link| link.chars.contains(&index))
    }

    /// Finds the character shown in a cell when the line is wrapped to a width.
    ///
    /// # Arguments
    /// * `columns` - Row width in cells.
    /// * `row` - The wrapped row.
    /// * `column` - The cell.
    ///
    /// # Returns
    /// The character index, or `None` past the text.
    pub fn index_at(&self, columns: u16, row: usize, column: u16) -> Option<usize> {
        wrap::place(self, columns.max(2))
            .skip_while(|(placed, _, _)| *placed < row)
            .take_while(|(placed, _, _)| *placed == row)
            .find(|(_, start, cluster)| *start <= column && column < *start + cluster.width)
            .and_then(|(_, _, cluster)| usize::try_from(cluster.index).ok())
    }

    /// Counts the rows the line takes when wrapped to a width.
    ///
    /// # Arguments
    /// * `columns` - Row width in cells.
    ///
    /// # Returns
    /// At least one row; double-width characters never straddle two rows.
    pub fn visual_rows(&self, columns: u16) -> usize {
        let columns = columns.max(2);
        if !self.wide {
            let rows = self.cells.div_ceil(u32::from(columns)).max(1);
            return usize::try_from(rows).unwrap_or(usize::MAX);
        }
        wrap::place(self, columns)
            .last()
            .map_or(1, |(row, _, _)| row + 1)
    }

    /// Returns the text of some cells of one wrapped row.
    ///
    /// # Arguments
    /// * `columns` - Row width in cells.
    /// * `row` - The wrapped row.
    /// * `cells` - The columns to copy; a double-width character counts when its first cell is inside.
    ///
    /// # Returns
    /// The characters with their zero-width marks.
    pub fn row_text(&self, columns: u16, row: usize, cells: Range<u16>) -> String {
        wrap::place(self, columns.max(2))
            .skip_while(|(placed, _, _)| *placed < row)
            .take_while(|(placed, _, _)| *placed == row)
            .filter(|(_, column, _)| cells.contains(column))
            .map(|(_, _, cluster)| cluster.text)
            .collect()
    }

    /// Fills in the cell width from the text.
    ///
    /// # Returns
    /// Replaces every character in a byte range with `*`, keeping character counts and styles.
    ///
    /// # Arguments
    /// * `bytes` - The range in `text()`; it is widened to character boundaries.
    ///
    /// # Returns
    /// True when a character changed; hyperlinks touching the range are dropped.
    pub fn mask(&mut self, bytes: Range<usize>) -> bool {
        let mut text = String::with_capacity(self.text.len());
        let (mut first, mut last) = (None, 0u32);
        for (index, (offset, ch)) in self.text.char_indices().enumerate() {
            let end = offset + ch.len_utf8();
            if end > bytes.start && offset < bytes.end {
                let index = u32::try_from(index).unwrap_or(u32::MAX);
                first.get_or_insert(index);
                last = index + 1;
                text.push('*');
            } else {
                text.push(ch);
            }
        }
        let Some(first) = first else {
            return false;
        };
        self.links
            .retain(|link| link.end <= first || link.start >= last);
        self.text = text;
        *self = std::mem::take(self).measured();
        true
    }

    /// Lists the OSC 8 hyperlink targets on the line.
    ///
    /// # Returns
    /// Each target once per run, in order.
    pub fn hyperlinks(&self) -> Vec<&str> {
        self.links.iter().map(|link| &*link.uri).collect()
    }

    /// Drops the OSC 8 hyperlinks whose target fails a test.
    ///
    /// # Arguments
    /// * `keep` - Returns true for targets to keep.
    pub fn retain_hyperlinks(&mut self, keep: impl Fn(&str) -> bool) {
        self.links.retain(|link| keep(&link.uri));
    }

    /// The line, ready to wrap.
    pub(crate) fn measured(mut self) -> Self {
        (self.cells, self.wide) = wrap::measure(&self);
        self
    }

    /// Estimates the heap bytes held by the line.
    ///
    /// # Returns
    /// Text, run and link capacity in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.text.capacity()
            + self.runs.capacity() * std::mem::size_of::<StyleRun>()
            + self.links.capacity() * std::mem::size_of::<LinkRun>()
    }
}

#[derive(Default)]
struct LineBuilder {
    line: FrozenLine,
    chars: u32,
    kept_bytes: usize,
    kept_chars: u32,
    link: Option<(u32, Arc<str>)>,
}

impl LineBuilder {
    /// Appends one cell.
    ///
    /// # Arguments
    /// * `cell` - A non-spacer grid cell.
    fn push(&mut self, cell: &Cell) {
        let style = Style::of(cell);
        let start = self.chars;
        self.line.text.push(cell.c);
        let mut count = 1;
        if let Some(marks) = cell.zerowidth() {
            self.line.text.extend(marks);
            count += u32::try_from(marks.len()).unwrap_or(0);
        }
        self.chars += count;
        match self.line.runs.last_mut() {
            Some(run) if run.style == style => run.chars += count,
            _ => self.line.runs.push(StyleRun {
                chars: count,
                style,
            }),
        }
        self.push_link(cell, start);
        let blank = matches!(cell.c, ' ' | '\t') && style.blank() && count == 1;
        if !blank {
            self.kept_bytes = self.line.text.len();
            self.kept_chars = self.chars;
        }
    }

    /// Extends or closes the hyperlink run with the cell's OSC 8 target.
    ///
    /// # Arguments
    /// * `cell` - The cell just pushed.
    /// * `start` - Its first character index.
    fn push_link(&mut self, cell: &Cell, start: u32) {
        let uri = cell.hyperlink().map(|link| link.uri().to_string());
        let same = matches!((&self.link, &uri), (Some((_, open)), Some(uri)) if **open == **uri);
        if same {
            return;
        }
        self.close_link(start);
        self.link = uri.map(|uri| (start, Arc::from(uri)));
    }

    /// Records the open hyperlink as ending before a character index.
    ///
    /// # Arguments
    /// * `end` - The exclusive end.
    fn close_link(&mut self, end: u32) {
        if let Some((start, uri)) = self.link.take() {
            let end = end.min(self.kept_chars.max(start));
            if end > start {
                self.line.links.push(LinkRun { start, end, uri });
            }
        }
    }

    /// Finishes the logical line, dropping trailing blanks.
    ///
    /// # Arguments
    /// * `broken` - Whether the line continues in the next one.
    ///
    /// # Returns
    /// The frozen line.
    fn finish(mut self, broken: bool) -> FrozenLine {
        let end = self.chars;
        if broken {
            self.kept_bytes = self.line.text.len();
            self.kept_chars = end;
        }
        self.close_link(end);
        let mut line = self.line;
        line.text.truncate(self.kept_bytes);
        let mut remaining = self.kept_chars;
        line.runs.retain_mut(|run| {
            let chars = run.chars.min(remaining);
            remaining -= chars;
            run.chars = chars;
            chars > 0
        });
        line.links.retain(|link| link.start < self.kept_chars);
        line.broken = broken;
        line.text.shrink_to_fit();
        line.runs.shrink_to_fit();
        line.measured()
    }
}

/// Converts grid rows into logical lines, joining soft-wrapped rows.
///
/// # Arguments
/// * `term` - The terminal.
/// * `top` - First grid line, negative for history.
/// * `bottom` - Last grid line, inclusive.
///
/// # Returns
/// The logical lines; a last row that wraps yields a line marked as continuing.
pub(crate) fn freeze<T>(term: &Term<T>, top: Line, bottom: Line) -> Vec<FrozenLine> {
    let grid = term.grid();
    let columns = grid.columns();
    let mut lines = Vec::new();
    let mut builder = LineBuilder::default();
    let mut open = false;
    for line in top.0..=bottom.0 {
        let row = &grid[Line(line)];
        for column in 0..columns {
            let cell = &row[Column(column)];
            if !cell.flags.intersects(SPACERS) {
                builder.push(cell);
            }
        }
        open = row[Column(columns - 1)].flags.contains(Flags::WRAPLINE);
        if !open {
            lines.push(std::mem::take(&mut builder).finish(false));
        }
    }
    if open {
        lines.push(builder.finish(true));
    }
    lines
}

/// Removes empty lines at the end of a block's output.
///
/// # Arguments
/// * `lines` - The lines to trim in place.
pub(crate) fn trim_trailing_empty(lines: &mut Vec<FrozenLine>) {
    while lines.last().is_some_and(FrozenLine::is_empty) {
        lines.pop();
    }
}

/// Tells whether a grid row continues on the next row.
///
/// # Arguments
/// * `term` - The terminal.
/// * `line` - The grid line.
///
/// # Returns
/// True when the row is soft-wrapped.
pub(crate) fn wraps<T>(term: &Term<T>, line: Line) -> bool {
    let grid = term.grid();
    grid[line][Column(grid.columns() - 1)]
        .flags
        .contains(Flags::WRAPLINE)
}
