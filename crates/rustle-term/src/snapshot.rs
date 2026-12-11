use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, CursorShape as AnsiCursorShape, NamedColor};
use rustle_core::color::Rgba;

use crate::palette::{ColorResolver, Palette};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UnderlineStyle {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub column: u16,
    pub cells: u16,
    pub text: String,
    pub color: Rgba,
    pub bold: bool,
    pub italic: bool,
    pub underline: UnderlineStyle,
    pub underline_color: Rgba,
    pub strikethrough: bool,
    pub wide: bool,
}

impl TextRun {
    /// Tells whether two cells can share one shaped run.
    ///
    /// # Arguments
    /// * `other` - The style of the next cell, as a one-cell run.
    ///
    /// # Returns
    /// True when color, weight, slant and decorations match.
    fn same_style(&self, other: &TextRun) -> bool {
        self.color == other.color
            && self.bold == other.bold
            && self.italic == other.italic
            && self.underline == other.underline
            && self.underline_color == other.underline_color
            && self.strikethrough == other.strikethrough
    }

    /// Tells whether the run draws decorations that must survive blank cells.
    ///
    /// # Returns
    /// True for underlined or struck-through runs.
    fn decorated(&self) -> bool {
        self.underline != UnderlineStyle::None || self.strikethrough
    }

    /// Tells whether the run is a box-drawing or block-element cell that renderers may draw themselves.
    ///
    /// # Returns
    /// True for characters in U+2500..=U+259F.
    pub fn drawn(&self) -> bool {
        self.text
            .chars()
            .next()
            .is_some_and(|character| ('\u{2500}'..='\u{259F}').contains(&character))
    }

    /// Drops trailing blanks from an undecorated run.
    fn trim_trailing_blanks(&mut self) {
        if self.decorated() {
            return;
        }
        while self.text.ends_with(' ') {
            self.text.pop();
            self.cells -= 1;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackgroundRun {
    pub column: u16,
    pub cells: u16,
    pub color: Rgba,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub text: Vec<TextRun>,
    pub backgrounds: Vec<BackgroundRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Beam,
    Underline,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CursorSnapshot {
    pub row: u16,
    pub column: u16,
    pub cells: u16,
    pub shape: CursorShape,
    pub color: Rgba,
    pub glyph: Option<TextRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionSpan {
    pub row: u16,
    pub column: u16,
    pub cells: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub columns: u16,
    pub rows: Vec<Row>,
    pub background: Rgba,
    pub foreground: Rgba,
    pub cursor: Option<CursorSnapshot>,
    pub selection: Vec<SelectionSpan>,
    pub display_offset: usize,
    pub history_size: usize,
    pub alt_screen: bool,
}

struct CellStyle {
    run: TextRun,
    background: Option<Rgba>,
}

pub(crate) struct LinkMarks {
    pub visible: Vec<(Point, Point)>,
    pub hovered: Option<(Point, Point)>,
}

impl LinkMarks {
    /// Underlines a link cell, and paints it in the link color when its link is hovered.
    ///
    /// # Arguments
    /// * `style` - The resolved cell.
    /// * `point` - The cell's grid point.
    /// * `next` - Index of the first visible link not yet passed; cells arrive in reading order.
    /// * `color` - The link color.
    fn apply(&self, style: &mut CellStyle, point: Point, next: &mut usize, color: Rgba) {
        while self.visible.get(*next).is_some_and(|range| range.1 < point) {
            *next += 1;
        }
        let contains = |range: &(Point, Point)| range.0 <= point && point <= range.1;
        let run = &mut style.run;
        if self.hovered.as_ref().is_some_and(contains) {
            run.color = color;
            run.underline_color = color;
            if run.underline == UnderlineStyle::None {
                run.underline = UnderlineStyle::Single;
            }
        } else if run.underline == UnderlineStyle::None
            && self.visible.get(*next).is_some_and(contains)
        {
            run.underline = UnderlineStyle::Single;
            run.underline_color = run.color;
        }
    }
}

/// Resolves the colors and attributes of one cell.
///
/// # Arguments
/// * `cell` - The grid cell.
/// * `column` - Its column.
/// * `resolver` - Palette plus program overrides.
///
/// # Returns
/// A one-cell text run and the background to paint, if not the default.
fn cell_style(cell: &Cell, column: u16, resolver: &ColorResolver<'_>) -> CellStyle {
    let flags = cell.flags;
    let mut foreground = resolver.color(cell.fg);
    let mut background = resolver.color(cell.bg);
    if flags.contains(Flags::DIM) {
        foreground = resolver.dim(foreground);
    }
    let inverse = flags.contains(Flags::INVERSE);
    if inverse {
        std::mem::swap(&mut foreground, &mut background);
    }
    let paints_background = inverse || cell.bg != Color::Named(NamedColor::Background);
    if paints_background {
        let source = if inverse { cell.bg } else { cell.fg };
        foreground = resolver.legible(source, foreground, background);
    }
    if flags.contains(Flags::HIDDEN) {
        foreground = background;
    }
    let underline = if flags.contains(Flags::DOUBLE_UNDERLINE) {
        UnderlineStyle::Double
    } else if flags.contains(Flags::UNDERCURL) {
        UnderlineStyle::Curly
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        UnderlineStyle::Dotted
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        UnderlineStyle::Dashed
    } else if flags.contains(Flags::UNDERLINE) {
        UnderlineStyle::Single
    } else {
        UnderlineStyle::None
    };
    let underline_color = cell
        .underline_color()
        .map_or(foreground, |color| resolver.color(color));
    let mut text = String::new();
    text.push(cell.c);
    if let Some(marks) = cell.zerowidth() {
        text.extend(marks);
    }
    let wide = flags.contains(Flags::WIDE_CHAR);
    CellStyle {
        run: TextRun {
            column,
            cells: if wide { 2 } else { 1 },
            text,
            color: foreground,
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            underline,
            underline_color,
            strikethrough: flags.contains(Flags::STRIKEOUT),
            wide,
        },
        background: paints_background.then_some(background),
    }
}

#[derive(Default)]
struct RowBuilder {
    row: Row,
    open: Option<TextRun>,
}

impl RowBuilder {
    /// Adds one cell to the row, merging it into the open run when possible.
    ///
    /// # Arguments
    /// * `style` - The resolved cell.
    /// * `hidden` - Whether the cell's glyph is invisible.
    fn push(&mut self, style: CellStyle, hidden: bool) {
        let CellStyle { run, background } = style;
        if let Some(color) = background {
            self.push_background(run.column, run.cells, color);
        }
        let blank = run.text == " " && !run.decorated();
        if hidden || (blank && self.open.is_none()) {
            self.close();
            return;
        }
        if run.wide || run.drawn() {
            self.close();
            self.row.text.push(run);
            return;
        }
        match &mut self.open {
            Some(open) if open.same_style(&run) || (blank && !open.decorated()) => {
                open.text.push_str(&run.text);
                open.cells += 1;
            }
            _ if blank => self.close(),
            _ => {
                self.close();
                self.open = Some(run);
            }
        }
    }

    /// Paints a background cell, extending the previous run when adjacent and equal.
    ///
    /// # Arguments
    /// * `column` - First column.
    /// * `cells` - Number of columns.
    /// * `color` - The background color.
    fn push_background(&mut self, column: u16, cells: u16, color: Rgba) {
        if let Some(last) = self.row.backgrounds.last_mut()
            && last.color == color
            && last.column + last.cells == column
        {
            last.cells += cells;
            return;
        }
        self.row.backgrounds.push(BackgroundRun {
            column,
            cells,
            color,
        });
    }

    /// Closes the open text run.
    fn close(&mut self) {
        if let Some(mut run) = self.open.take() {
            run.trim_trailing_blanks();
            if run.cells > 0 {
                self.row.text.push(run);
            }
        }
    }

    /// Finishes the row.
    ///
    /// # Returns
    /// The row with every run closed.
    fn finish(mut self) -> Row {
        self.close();
        self.row
    }
}

/// Converts a viewport row to a grid line.
///
/// # Arguments
/// * `row` - Row counted from the top of the viewport.
/// * `display_offset` - Lines scrolled back into history.
///
/// # Returns
/// The grid line; negative lines are history.
pub(crate) fn viewport_to_line(row: usize, display_offset: usize) -> Line {
    Line(i32::try_from(row).unwrap_or(i32::MAX) - i32::try_from(display_offset).unwrap_or(i32::MAX))
}

/// Converts a grid line to a viewport row.
///
/// # Arguments
/// * `line` - The grid line.
/// * `display_offset` - Lines scrolled back into history.
/// * `rows` - Viewport height.
///
/// # Returns
/// The row, or `None` when the line is outside the viewport.
pub(crate) fn line_to_viewport(line: Line, display_offset: usize, rows: usize) -> Option<u16> {
    let row = i64::from(line.0) + i64::try_from(display_offset).ok()?;
    let row = usize::try_from(row).ok()?;
    if row < rows {
        u16::try_from(row).ok()
    } else {
        None
    }
}

/// Builds the render snapshot of the visible grid.
///
/// # Arguments
/// * `term` - The terminal state.
/// * `palette` - The theme palette.
/// * `links` - Visible and hovered link cells.
///
/// # Returns
/// Rows of shaped-ready runs, cursor, selection and scroll state.
pub(crate) fn build<T: EventListener>(
    term: &Term<T>,
    palette: &Palette,
    links: &LinkMarks,
) -> Snapshot {
    let resolver = ColorResolver {
        palette,
        overrides: term.colors(),
    };
    let content = term.renderable_content();
    let display_offset = content.display_offset;
    let screen_lines = term.screen_lines();
    let columns = term.columns();
    let mut builders: Vec<RowBuilder> = (0..screen_lines).map(|_| RowBuilder::default()).collect();
    let mut next_link = 0;
    for indexed in content.display_iter {
        let Some(row) = line_to_viewport(indexed.point.line, display_offset, screen_lines) else {
            continue;
        };
        let cell = indexed.cell;
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let column = u16::try_from(indexed.point.column.0).unwrap_or(u16::MAX);
        let mut style = cell_style(cell, column, &resolver);
        links.apply(&mut style, indexed.point, &mut next_link, palette.link);
        builders[usize::from(row)].push(style, cell.flags.contains(Flags::HIDDEN));
    }
    let cursor = cursor_snapshot(term, &content.cursor, display_offset, &resolver);
    let selection = content
        .selection
        .map(|range| selection_spans(range, display_offset, screen_lines, columns))
        .unwrap_or_default();
    Snapshot {
        columns: u16::try_from(columns).unwrap_or(u16::MAX),
        rows: builders.into_iter().map(RowBuilder::finish).collect(),
        background: resolver.slot(NamedColor::Background as usize),
        foreground: resolver.slot(NamedColor::Foreground as usize),
        cursor,
        selection,
        display_offset,
        history_size: term.grid().history_size(),
        alt_screen: content
            .mode
            .contains(alacritty_terminal::term::TermMode::ALT_SCREEN),
    }
}

/// Describes the cursor for painting.
///
/// # Arguments
/// * `term` - The terminal state.
/// * `cursor` - The renderable cursor.
/// * `display_offset` - Lines scrolled back into history.
/// * `resolver` - Palette plus program overrides.
///
/// # Returns
/// The cursor, or `None` when it is hidden or scrolled out of view.
fn cursor_snapshot<T>(
    term: &Term<T>,
    cursor: &alacritty_terminal::term::RenderableCursor,
    display_offset: usize,
    resolver: &ColorResolver<'_>,
) -> Option<CursorSnapshot> {
    let shape = match cursor.shape {
        AnsiCursorShape::Hidden => return None,
        AnsiCursorShape::Block => CursorShape::Block,
        AnsiCursorShape::HollowBlock => CursorShape::HollowBlock,
        AnsiCursorShape::Beam => CursorShape::Beam,
        AnsiCursorShape::Underline => CursorShape::Underline,
    };
    let row = line_to_viewport(cursor.point.line, display_offset, term.screen_lines())?;
    let column = cursor.point.column.0.min(term.columns().saturating_sub(1));
    let cell = &term.grid()[Point::new(cursor.point.line, Column(column))];
    let column = u16::try_from(column).ok()?;
    let color = resolver.slot(NamedColor::Cursor as usize);
    let mut style = cell_style(cell, column, resolver);
    let cells = style.run.cells;
    let visible = cell.c != ' ' && !cell.flags.contains(Flags::HIDDEN);
    style.run.color = style
        .background
        .unwrap_or_else(|| resolver.slot(NamedColor::Background as usize));
    Some(CursorSnapshot {
        row,
        column,
        cells,
        shape,
        color,
        glyph: visible.then_some(style.run),
    })
}

/// Clips a selection to the viewport, one span per row.
///
/// # Arguments
/// * `range` - The selection in grid coordinates.
/// * `display_offset` - Lines scrolled back into history.
/// * `rows` - Viewport height.
/// * `columns` - Viewport width.
///
/// # Returns
/// The highlighted cells of each visible row.
fn selection_spans(
    range: alacritty_terminal::selection::SelectionRange,
    display_offset: usize,
    rows: usize,
    columns: usize,
) -> Vec<SelectionSpan> {
    let last = columns.saturating_sub(1);
    (0..rows)
        .filter_map(|row| {
            let line = viewport_to_line(row, display_offset);
            if line < range.start.line || line > range.end.line {
                return None;
            }
            let (start, end) = if range.is_block {
                (range.start.column.0, range.end.column.0)
            } else {
                let start = if line == range.start.line {
                    range.start.column.0
                } else {
                    0
                };
                let end = if line == range.end.line {
                    range.end.column.0
                } else {
                    last
                };
                (start, end)
            };
            let end = end.min(last);
            (start <= end).then(|| SelectionSpan {
                row: u16::try_from(row).unwrap_or(u16::MAX),
                column: u16::try_from(start).unwrap_or(u16::MAX),
                cells: u16::try_from(end - start + 1).unwrap_or(u16::MAX),
            })
        })
        .collect()
}
