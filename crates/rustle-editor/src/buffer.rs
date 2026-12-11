use std::ops::Range;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};
use unicode_width::UnicodeWidthStr;

const UNDO_LIMIT: usize = 200;
pub const TAB_CELLS: usize = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    /// Creates an empty selection at an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset of the cursor.
    ///
    /// # Returns
    /// The collapsed selection.
    pub fn cursor(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    /// Returns the selected bytes in text order.
    ///
    /// # Returns
    /// The range from the lower to the higher end.
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Tells whether the selection is only a cursor.
    ///
    /// # Returns
    /// True when anchor and head are equal.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Up,
    Down,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Insert,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    selection: Selection,
}

#[derive(Debug, Clone, Default)]
pub struct Buffer {
    text: String,
    selection: Selection,
    goal: Option<usize>,
    marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    group: Option<(EditKind, usize)>,
}

impl Buffer {
    /// Creates an empty buffer.
    ///
    /// # Returns
    /// The buffer with the cursor at offset 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the whole text, including any IME composition.
    ///
    /// # Returns
    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Tells whether the buffer holds no text.
    ///
    /// # Returns
    /// True when the text is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Returns the selection; an empty one is the cursor.
    ///
    /// # Returns
    /// Anchor and head byte offsets.
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Returns the cursor, the moving end of the selection.
    ///
    /// # Returns
    /// The head byte offset.
    pub fn cursor(&self) -> usize {
        self.selection.head
    }

    /// Returns the text being composed by the input method.
    ///
    /// # Returns
    /// The marked byte range, if a composition is active.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Returns the selected text.
    ///
    /// # Returns
    /// The text inside the selection; empty for a cursor.
    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.range()]
    }

    /// Replaces the whole text, puts the cursor at the end and forgets undo history.
    ///
    /// # Arguments
    /// * `text` - The new text.
    pub fn set_text(&mut self, text: &str) {
        self.text = text.to_string();
        self.selection = Selection::cursor(self.text.len());
        self.goal = None;
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.group = None;
    }

    /// Takes the text out, leaving the buffer empty.
    ///
    /// # Returns
    /// The text the buffer held.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.set_text("");
        text
    }

    /// Types text over the selection or the IME composition.
    ///
    /// # Arguments
    /// * `text` - The text to insert.
    pub fn insert(&mut self, text: &str) {
        let range = match self.marked.take() {
            Some(range) => range,
            None => {
                let range = self.selection.range();
                let joinable = range.is_empty()
                    && text.graphemes(true).count() == 1
                    && !text.chars().all(char::is_whitespace);
                self.checkpoint(EditKind::Insert, range.start, joinable);
                range
            }
        };
        self.splice(range, text);
        self.group = Some((EditKind::Insert, self.cursor()));
    }

    /// Replaces a range, as the input method does for accents and suggestions.
    ///
    /// # Arguments
    /// * `range` - Byte range to replace, clamped to the text.
    /// * `text` - The replacement.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let start = self.snap_char(range.start);
        let end = self.snap_char(range.end).max(start);
        self.marked = None;
        self.checkpoint(EditKind::Insert, start, false);
        self.splice(start..end, text);
        self.group = None;
    }

    /// Deletes the selection, or the text between the cursor and where a motion would take it.
    ///
    /// # Arguments
    /// * `motion` - The extent of the deletion when nothing is selected.
    pub fn delete(&mut self, motion: Motion) {
        self.marked = None;
        let range = if self.selection.is_empty() {
            let target = self.target(motion);
            self.cursor().min(target)..self.cursor().max(target)
        } else {
            self.selection.range()
        };
        if range.is_empty() {
            return;
        }
        let joinable = self.selection.is_empty() && matches!(motion, Motion::Left | Motion::Right);
        self.checkpoint(EditKind::Delete, self.cursor(), joinable);
        self.splice(range, "");
        self.group = Some((EditKind::Delete, self.cursor()));
    }

    /// Moves the cursor, or the head of the selection when extending.
    ///
    /// # Arguments
    /// * `motion` - Where to move.
    /// * `extend` - True to keep the anchor and grow or shrink the selection.
    pub fn move_to(&mut self, motion: Motion, extend: bool) {
        let collapse = !extend && !self.selection.is_empty();
        let head = match motion {
            Motion::Left if collapse => self.selection.range().start,
            Motion::Right if collapse => self.selection.range().end,
            _ => self.target(motion),
        };
        let goal = matches!(motion, Motion::Up | Motion::Down)
            .then(|| self.goal.unwrap_or_else(|| self.column(self.cursor())));
        self.select(head, extend);
        self.goal = goal;
    }

    /// Places the cursor at an offset, as a mouse click does.
    ///
    /// # Arguments
    /// * `offset` - Byte offset, snapped to the grapheme that contains it.
    /// * `extend` - True to keep the anchor.
    pub fn set_cursor(&mut self, offset: usize, extend: bool) {
        let offset = self.snap(offset);
        self.select(offset, extend);
    }

    /// Selects all text.
    pub fn select_all(&mut self) {
        self.selection = Selection {
            anchor: 0,
            head: self.text.len(),
        };
        self.goal = None;
        self.group = None;
    }

    /// Selects the word under an offset, or the single character there when it is not part of a word.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    pub fn select_word_at(&mut self, offset: usize) {
        let mut offset = self.snap(offset);
        if offset == self.text.len() && offset > 0 {
            offset = self.prev_boundary(offset);
        }
        let next = self.next_boundary(offset);
        let range = if is_word(&self.text[offset..next]) {
            let start = self.text[..offset]
                .grapheme_indices(true)
                .rev()
                .take_while(|(_, grapheme)| is_word(grapheme))
                .last()
                .map_or(offset, |(index, _)| index);
            let end = self.text[offset..]
                .grapheme_indices(true)
                .take_while(|(_, grapheme)| is_word(grapheme))
                .last()
                .map_or(next, |(index, grapheme)| offset + index + grapheme.len());
            start..end
        } else {
            offset..next
        };
        self.select_range(range);
    }

    /// Selects the line under an offset, without its newline.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    pub fn select_line_at(&mut self, offset: usize) {
        let offset = self.snap(offset);
        self.select_range(self.line_start(offset)..self.line_end(offset));
    }

    /// Restores the text as it was before the last edit group.
    ///
    /// # Returns
    /// False when there was nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// Re-applies the last undone edit group.
    ///
    /// # Returns
    /// False when there was nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// Shows the input method's composition in place of the selection or the previous composition.
    ///
    /// # Arguments
    /// * `text` - The composed text; empty ends the composition.
    /// * `selected` - Byte range selected inside `text`, the cursor at its end when absent.
    pub fn set_marked(&mut self, text: &str, selected: Option<Range<usize>>) {
        let range = match self.marked.clone() {
            Some(range) => range,
            None => {
                let range = self.selection.range();
                self.checkpoint(EditKind::Insert, range.start, false);
                range
            }
        };
        self.text.replace_range(range.clone(), text);
        let start = range.start;
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        let selected = selected.unwrap_or(text.len()..text.len());
        let anchor = start + floor_char(text, selected.start.min(text.len()));
        let head = start + floor_char(text, selected.end.min(text.len()));
        self.selection = Selection { anchor, head };
        self.goal = None;
        self.group = None;
    }

    /// Keeps the composed text as typed text and ends the composition.
    pub fn unmark(&mut self) {
        if self.marked.take().is_some() {
            self.group = Some((EditKind::Insert, self.cursor()));
        }
    }

    /// Tells whether the cursor is on the first line.
    ///
    /// # Returns
    /// True when no newline precedes the cursor.
    pub fn on_first_line(&self) -> bool {
        self.line_start(self.cursor()) == 0
    }

    /// Tells whether the cursor is on the last line.
    ///
    /// # Returns
    /// True when no newline follows the cursor.
    pub fn on_last_line(&self) -> bool {
        self.line_end(self.cursor()) == self.text.len()
    }

    /// Converts an offset to its line and display column.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The zero-based line and the cells before the offset on that line.
    pub fn position(&self, offset: usize) -> (usize, usize) {
        let offset = self.snap_char(offset);
        let line = self.text[..offset].matches('\n').count();
        (line, self.column(offset))
    }

    /// Converts a line and display column to the nearest grapheme boundary.
    ///
    /// # Arguments
    /// * `line` - Zero-based line, clamped to the last one.
    /// * `column` - Display cells from the line start.
    ///
    /// # Returns
    /// The byte offset of the grapheme starting at or before the column.
    pub fn offset_at(&self, line: usize, column: usize) -> usize {
        let start = match line.checked_sub(1) {
            None => 0,
            Some(previous) => self
                .text
                .match_indices('\n')
                .nth(previous)
                .map_or_else(|| self.line_start(self.text.len()), |(index, _)| index + 1),
        };
        self.offset_at_column(start, column)
    }

    /// Finds where a motion would put the cursor.
    ///
    /// # Arguments
    /// * `motion` - The motion.
    ///
    /// # Returns
    /// The target byte offset.
    fn target(&self, motion: Motion) -> usize {
        let cursor = self.cursor();
        match motion {
            Motion::Left => self.prev_boundary(cursor),
            Motion::Right => self.next_boundary(cursor),
            Motion::WordLeft => self.word_left(cursor),
            Motion::WordRight => self.word_right(cursor),
            Motion::LineStart => self.line_start(cursor),
            Motion::LineEnd => self.line_end(cursor),
            Motion::Up => self.vertical(cursor, true),
            Motion::Down => self.vertical(cursor, false),
            Motion::Start => 0,
            Motion::End => self.text.len(),
        }
    }

    /// Finds the offset one line up or down at the remembered column.
    ///
    /// # Arguments
    /// * `offset` - The starting offset.
    /// * `up` - True to move up.
    ///
    /// # Returns
    /// The target offset; the text start or end past the first or last line.
    fn vertical(&self, offset: usize, up: bool) -> usize {
        let goal = self.goal.unwrap_or_else(|| self.column(offset));
        if up {
            let start = self.line_start(offset);
            match start.checked_sub(1) {
                Some(previous) => self.offset_at_column(self.line_start(previous), goal),
                None => 0,
            }
        } else {
            let end = self.line_end(offset);
            if end == self.text.len() {
                end
            } else {
                self.offset_at_column(end + 1, goal)
            }
        }
    }

    /// Finds the grapheme on a line that starts at or before a display column.
    ///
    /// # Arguments
    /// * `start` - Byte offset of the line start.
    /// * `column` - Display cells from the line start.
    ///
    /// # Returns
    /// The byte offset, the line end when the line is shorter.
    fn offset_at_column(&self, start: usize, column: usize) -> usize {
        let end = self.line_end(start);
        let mut width = 0;
        for (index, grapheme) in self.text[start..end].grapheme_indices(true) {
            let next = width + cells(grapheme);
            if next > column {
                return start + index;
            }
            width = next;
        }
        end
    }

    /// Measures the display cells between the line start and an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The column in cells.
    fn column(&self, offset: usize) -> usize {
        self.text[self.line_start(offset)..offset]
            .graphemes(true)
            .map(cells)
            .sum()
    }

    /// Finds the start of the line holding an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The byte after the previous newline, or 0.
    fn line_start(&self, offset: usize) -> usize {
        self.text[..offset].rfind('\n').map_or(0, |index| index + 1)
    }

    /// Finds the end of the line holding an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The offset of the next newline, or the text length.
    fn line_end(&self, offset: usize) -> usize {
        self.text[offset..]
            .find('\n')
            .map_or(self.text.len(), |index| offset + index)
    }

    /// Finds the start of the word before an offset, skipping separators first.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The byte offset of the word start.
    fn word_left(&self, offset: usize) -> usize {
        let mut graphemes = self.text[..offset].grapheme_indices(true).rev().peekable();
        let mut position = offset;
        while let Some((index, _)) = graphemes.next_if(|(_, grapheme)| !is_word(grapheme)) {
            position = index;
        }
        while let Some((index, _)) = graphemes.next_if(|(_, grapheme)| is_word(grapheme)) {
            position = index;
        }
        position
    }

    /// Finds the end of the word after an offset, skipping separators first.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The byte offset of the word end.
    fn word_right(&self, offset: usize) -> usize {
        let mut graphemes = self.text[offset..].grapheme_indices(true).peekable();
        let mut position = offset;
        while let Some((index, grapheme)) = graphemes.next_if(|(_, grapheme)| !is_word(grapheme)) {
            position = offset + index + grapheme.len();
        }
        while let Some((index, grapheme)) = graphemes.next_if(|(_, grapheme)| is_word(grapheme)) {
            position = offset + index + grapheme.len();
        }
        position
    }

    /// Finds the grapheme boundary before an offset.
    ///
    /// # Arguments
    /// * `offset` - A grapheme boundary.
    ///
    /// # Returns
    /// The previous boundary, or 0.
    fn prev_boundary(&self, offset: usize) -> usize {
        GraphemeCursor::new(offset, self.text.len(), true)
            .prev_boundary(&self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    /// Finds the grapheme boundary after an offset.
    ///
    /// # Arguments
    /// * `offset` - A grapheme boundary.
    ///
    /// # Returns
    /// The next boundary, or the text length.
    fn next_boundary(&self, offset: usize) -> usize {
        GraphemeCursor::new(offset, self.text.len(), true)
            .next_boundary(&self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(self.text.len())
    }

    /// Moves an offset back to the start of the grapheme that contains it.
    ///
    /// # Arguments
    /// * `offset` - Any byte offset.
    ///
    /// # Returns
    /// A grapheme boundary within the text.
    fn snap(&self, offset: usize) -> usize {
        let offset = self.snap_char(offset);
        let boundary = GraphemeCursor::new(offset, self.text.len(), true)
            .is_boundary(&self.text, 0)
            .unwrap_or(true);
        if boundary {
            offset
        } else {
            self.prev_boundary(offset)
        }
    }

    /// Moves an offset back to a character boundary inside the text.
    ///
    /// # Arguments
    /// * `offset` - Any byte offset.
    ///
    /// # Returns
    /// A character boundary within the text.
    fn snap_char(&self, offset: usize) -> usize {
        floor_char(&self.text, offset.min(self.text.len()))
    }

    /// Selects a range with the head at its end.
    ///
    /// # Arguments
    /// * `range` - Byte range on grapheme boundaries.
    fn select_range(&mut self, range: Range<usize>) {
        self.selection = Selection {
            anchor: range.start,
            head: range.end,
        };
        self.goal = None;
        self.group = None;
    }

    /// Moves the head, keeping the anchor when extending.
    ///
    /// # Arguments
    /// * `head` - The new head.
    /// * `extend` - True to keep the anchor.
    fn select(&mut self, head: usize, extend: bool) {
        self.selection = if extend {
            Selection {
                anchor: self.selection.anchor,
                head,
            }
        } else {
            Selection::cursor(head)
        };
        self.goal = None;
        self.group = None;
    }

    /// Replaces a range and puts the cursor after the new text.
    ///
    /// # Arguments
    /// * `range` - Byte range on character boundaries.
    /// * `text` - The replacement.
    fn splice(&mut self, range: Range<usize>, text: &str) {
        let start = range.start;
        self.text.replace_range(range, text);
        self.selection = Selection::cursor(start + text.len());
        self.goal = None;
    }

    /// Saves an undo step unless the edit continues the current group.
    ///
    /// # Arguments
    /// * `kind` - Insert or delete.
    /// * `at` - Where the edit happens.
    /// * `joinable` - True when the edit may extend the current group.
    fn checkpoint(&mut self, kind: EditKind, at: usize, joinable: bool) {
        self.redo.clear();
        if joinable && self.group == Some((kind, at)) {
            return;
        }
        self.undo.push(self.snapshot());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }

    /// Captures the text and selection.
    ///
    /// # Returns
    /// The snapshot.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            selection: self.selection,
        }
    }

    /// Restores a snapshot and ends any group or composition.
    ///
    /// # Arguments
    /// * `snapshot` - The saved state.
    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.selection = snapshot.selection;
        self.marked = None;
        self.goal = None;
        self.group = None;
    }
}

/// Tells whether a grapheme belongs to a word.
///
/// # Arguments
/// * `grapheme` - The grapheme.
///
/// # Returns
/// True for letters, digits and `_`.
fn is_word(grapheme: &str) -> bool {
    grapheme
        .chars()
        .next()
        .is_some_and(|first| first.is_alphanumeric() || first == '_')
}

/// Moves an offset back to a character boundary.
///
/// # Arguments
/// * `text` - The text.
/// * `offset` - Byte offset no greater than the length.
///
/// # Returns
/// The nearest character boundary at or before the offset.
fn floor_char(text: &str, offset: usize) -> usize {
    (0..=offset)
        .rev()
        .find(|index| text.is_char_boundary(*index))
        .unwrap_or(0)
}

/// Measures the display cells of one grapheme, a tab counting as a fixed indent.
///
/// # Arguments
/// * `grapheme` - One extended grapheme cluster.
///
/// # Returns
/// `TAB_CELLS` for a tab, else its East Asian width.
pub fn cells(grapheme: &str) -> usize {
    if grapheme == "\t" {
        TAB_CELLS
    } else {
        grapheme.width()
    }
}

/// Converts a UTF-16 offset, as the input method counts, to a byte offset.
///
/// # Arguments
/// * `text` - The text.
/// * `units` - UTF-16 code units from the start.
///
/// # Returns
/// The byte offset of the character boundary at or before it, clamped to the text.
pub fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut counted = 0;
    for (index, character) in text.char_indices() {
        let next = counted + character.len_utf16();
        if next > units {
            return index;
        }
        counted = next;
    }
    text.len()
}

/// Converts a byte offset to UTF-16 code units, as the input method counts.
///
/// # Arguments
/// * `text` - The text.
/// * `bytes` - Byte offset, clamped to the text.
///
/// # Returns
/// The UTF-16 code units before the offset.
pub fn byte_to_utf16(text: &str, bytes: usize) -> usize {
    text[..floor_char(text, bytes.min(text.len()))]
        .encode_utf16()
        .count()
}
