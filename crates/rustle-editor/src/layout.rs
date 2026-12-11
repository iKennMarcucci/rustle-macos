use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::cells;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    rows: Vec<Range<usize>>,
}

impl Default for Layout {
    fn default() -> Self {
        Self::new("", 1)
    }
}

impl Layout {
    /// Wraps text into rows of at most `columns` cells, breaking at newlines and before graphemes that do not fit.
    ///
    /// # Arguments
    /// * `text` - The editor text.
    /// * `columns` - Row width in cells, at least one.
    ///
    /// # Returns
    /// The rows; a full last row is followed by an empty one that holds the end-of-line caret.
    pub fn new(text: &str, columns: u16) -> Self {
        let columns = usize::from(columns.max(1));
        let mut rows = Vec::new();
        let mut start = 0;
        for line in text.split('\n') {
            let end = start + line.len();
            let mut row = start;
            let mut width = 0;
            for (index, grapheme) in line.grapheme_indices(true) {
                let size = cells(grapheme);
                if width > 0 && width + size > columns {
                    rows.push(row..start + index);
                    row = start + index;
                    width = 0;
                }
                width += size;
            }
            rows.push(row..end);
            if width >= columns {
                rows.push(end..end);
            }
            start = end + 1;
        }
        Self { rows }
    }

    /// Returns the byte range of every row, newlines excluded.
    ///
    /// # Returns
    /// The rows in text order; never empty.
    pub fn rows(&self) -> &[Range<usize>] {
        &self.rows
    }

    /// Finds the cell where the caret at an offset is drawn.
    ///
    /// # Arguments
    /// * `text` - The text the layout was built from.
    /// * `offset` - Byte offset on a grapheme boundary.
    ///
    /// # Returns
    /// The row and the cells before the offset on that row.
    pub fn locate(&self, text: &str, offset: usize) -> (usize, usize) {
        let offset = offset.min(text.len());
        let row = self
            .rows
            .partition_point(|range| range.start <= offset)
            .saturating_sub(1);
        let range = &self.rows[row];
        let end = offset.clamp(range.start, range.end);
        (row, width(&text[range.start..end]))
    }

    /// Finds the offset a click on a cell puts the caret at.
    ///
    /// # Arguments
    /// * `text` - The text the layout was built from.
    /// * `row` - Row, clamped to the last one.
    /// * `column` - Cell boundary counted from the row start.
    ///
    /// # Returns
    /// The start of the grapheme covering the boundary, or the row end past it.
    pub fn offset_at(&self, text: &str, row: usize, column: usize) -> usize {
        let range = &self.rows[row.min(self.rows.len() - 1)];
        let mut width = 0;
        let mut last = range.start;
        for (index, grapheme) in text[range.clone()].grapheme_indices(true) {
            let size = cells(grapheme);
            if width + size > column {
                return range.start + index;
            }
            width += size;
            last = range.start + index;
        }
        let line_end = text
            .as_bytes()
            .get(range.end)
            .is_none_or(|byte| *byte == b'\n');
        if line_end || range.is_empty() {
            range.end
        } else {
            last
        }
    }
}

/// Measures the display cells of a piece of text.
///
/// # Arguments
/// * `text` - Text without newlines.
///
/// # Returns
/// The sum of its graphemes' cells.
pub fn width(text: &str) -> usize {
    text.graphemes(true).map(cells).sum()
}
