use unicode_width::UnicodeWidthChar;

use crate::frozen::{FrozenLine, PLAIN, Style};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cluster<'a> {
    pub text: &'a str,
    pub index: u32,
    pub width: u16,
    pub style: Style,
}

pub(crate) struct Clusters<'a> {
    line: &'a FrozenLine,
    byte: usize,
    index: u32,
    run: usize,
    run_start: u32,
}

impl<'a> Clusters<'a> {
    /// Starts at the first character of a line.
    ///
    /// # Arguments
    /// * `line` - The frozen line.
    ///
    /// # Returns
    /// The iterator.
    pub fn new(line: &'a FrozenLine) -> Self {
        Self {
            line,
            byte: 0,
            index: 0,
            run: 0,
            run_start: 0,
        }
    }

    /// Finds the style of a character, moving forward through the runs.
    ///
    /// # Arguments
    /// * `index` - The character index, never smaller than in the previous call.
    ///
    /// # Returns
    /// The style of the run holding the character.
    fn style_at(&mut self, index: u32) -> Style {
        while let Some(run) = self.line.runs.get(self.run) {
            if index < self.run_start + run.chars {
                return run.style;
            }
            self.run_start += run.chars;
            self.run += 1;
        }
        PLAIN
    }
}

impl<'a> Iterator for Clusters<'a> {
    type Item = Cluster<'a>;

    /// Yields a base character with the zero-width marks that follow it.
    ///
    /// # Returns
    /// The next cluster, or `None` at the end of the line.
    fn next(&mut self) -> Option<Self::Item> {
        let rest = &self.line.text[self.byte..];
        let mut characters = rest.char_indices();
        let (_, base) = characters.next()?;
        let mut end = base.len_utf8();
        let mut count = 1;
        for (offset, mark) in characters {
            if mark.width() != Some(0) {
                break;
            }
            end = offset + mark.len_utf8();
            count += 1;
        }
        let index = self.index;
        let style = self.style_at(index);
        let width = u16::try_from(base.width().unwrap_or(1).clamp(1, 2)).unwrap_or(1);
        self.byte += end;
        self.index += count;
        Some(Cluster {
            text: &rest[..end],
            index,
            width,
            style,
        })
    }
}

/// Places every cluster of a line on rows of a given width.
///
/// # Arguments
/// * `line` - The frozen line.
/// * `columns` - Row width in cells.
///
/// # Returns
/// Each cluster with its row and column; a wide character that does not fit moves to the next row.
pub(crate) fn place(
    line: &FrozenLine,
    columns: u16,
) -> impl Iterator<Item = (usize, u16, Cluster<'_>)> {
    let mut row = 0;
    let mut column = 0u16;
    Clusters::new(line).map(move |cluster| {
        if column > 0 && column + cluster.width > columns {
            row += 1;
            column = 0;
        }
        let placed = (row, column, cluster);
        column += cluster.width;
        placed
    })
}

/// Measures a line in cells.
///
/// # Arguments
/// * `line` - The frozen line.
///
/// # Returns
/// Its width in cells and whether it holds a double-width character.
pub(crate) fn measure(line: &FrozenLine) -> (u32, bool) {
    Clusters::new(line).fold((0, false), |(cells, wide), cluster| {
        (cells + u32::from(cluster.width), wide || cluster.width == 2)
    })
}
