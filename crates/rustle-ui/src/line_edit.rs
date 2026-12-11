use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

const UNDO_LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEdit {
    text: String,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl LineEdit {
    /// Creates an editor holding a single line of text, caret at the end.
    ///
    /// # Arguments
    /// * `text` - Initial content; line breaks are replaced by spaces.
    ///
    /// # Returns
    /// The editor.
    pub fn new(text: &str) -> Self {
        let text = single_line(text);
        let end = text.len();
        Self {
            text,
            selection: end..end,
            ..Self::default()
        }
    }

    /// Returns the content.
    ///
    /// # Returns
    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the selected byte range.
    ///
    /// # Returns
    /// The selection, empty for a caret.
    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    /// Tells whether the selection was made right to left.
    ///
    /// # Returns
    /// True when the caret sits at the selection start.
    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    /// Returns the IME composition range.
    ///
    /// # Returns
    /// The marked byte range, if composing.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Returns the caret byte offset.
    ///
    /// # Returns
    /// The active end of the selection.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    /// Returns the selected text.
    ///
    /// # Returns
    /// The selected slice, empty for a caret.
    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    /// Replaces the whole content and records an undo step.
    ///
    /// # Arguments
    /// * `text` - The new content.
    pub fn set_text(&mut self, text: &str) {
        self.push_undo();
        self.text = single_line(text);
        let end = self.text.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
    }

    /// Collapses the selection to a caret.
    ///
    /// # Arguments
    /// * `offset` - Byte offset, clamped to a char boundary.
    pub fn move_to(&mut self, offset: usize) {
        let offset = self.clamp(offset);
        self.selection = offset..offset;
        self.reversed = false;
    }

    /// Extends the selection so the caret lands on an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset, clamped to a char boundary.
    pub fn select_to(&mut self, offset: usize) {
        let offset = self.clamp(offset);
        if self.reversed {
            self.selection.start = offset;
        } else {
            self.selection.end = offset;
        }
        if self.selection.end < self.selection.start {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
    }

    /// Selects everything.
    pub fn select_all(&mut self) {
        self.selection = 0..self.text.len();
        self.reversed = false;
    }

    /// Returns the grapheme boundary before an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The previous boundary, or 0.
    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    /// Returns the grapheme boundary after an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The next boundary, or the text length.
    pub fn next_boundary(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.text.len())
    }

    /// Returns the start of the word before an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The word start, or 0.
    pub fn previous_word(&self, offset: usize) -> usize {
        self.text
            .unicode_word_indices()
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    /// Returns the end of the word after an offset.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The word end, or the text length.
    pub fn next_word(&self, offset: usize) -> usize {
        self.text
            .unicode_word_indices()
            .map(|(index, word)| index + word.len())
            .find(|end| *end > offset)
            .unwrap_or(self.text.len())
    }

    /// Replaces a range (or the composition, or the selection) with text.
    ///
    /// # Arguments
    /// * `range` - Explicit byte range, if any.
    /// * `new_text` - The inserted text; line breaks become spaces.
    pub fn replace(&mut self, range: Option<Range<usize>>, new_text: &str) {
        let range = self.effective_range(range);
        self.push_undo();
        let new_text = single_line(new_text);
        self.text.replace_range(range.clone(), &new_text);
        let caret = range.start + new_text.len();
        self.selection = caret..caret;
        self.reversed = false;
        self.marked = None;
    }

    /// Replaces a range with IME composition text and marks it.
    ///
    /// # Arguments
    /// * `range` - Explicit byte range, if any.
    /// * `new_text` - The composition text.
    /// * `selected` - Selection inside the composition, in bytes relative to its start.
    pub fn replace_and_mark(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        selected: Option<Range<usize>>,
    ) {
        let range = self.effective_range(range);
        let new_text = single_line(new_text);
        self.text.replace_range(range.clone(), &new_text);
        let end = range.start + new_text.len();
        self.marked = (!new_text.is_empty()).then_some(range.start..end);
        self.selection = match selected {
            Some(inner) => {
                self.clamp(range.start + inner.start.min(new_text.len()))
                    ..self.clamp(range.start + inner.end.min(new_text.len()))
            }
            None => end..end,
        };
        self.reversed = false;
    }

    /// Ends the IME composition, keeping its text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Restores the state before the last edit.
    ///
    /// # Returns
    /// True when something was undone.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// Re-applies the last undone edit.
    ///
    /// # Returns
    /// True when something was redone.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// Converts a UTF-8 byte offset to UTF-16 code units.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// The UTF-16 offset.
    pub fn to_utf16(&self, offset: usize) -> usize {
        self.text[..self.clamp(offset)].encode_utf16().count()
    }

    /// Converts a UTF-16 offset to a UTF-8 byte offset.
    ///
    /// # Arguments
    /// * `offset` - UTF-16 code units.
    ///
    /// # Returns
    /// The byte offset, clamped to the text.
    pub fn from_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        for (index, ch) in self.text.char_indices() {
            if units >= offset {
                return index;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    /// Converts a UTF-16 range to a byte range.
    ///
    /// # Arguments
    /// * `range` - UTF-16 range.
    ///
    /// # Returns
    /// The byte range.
    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.from_utf16(range.start)..self.from_utf16(range.end)
    }

    /// Converts a byte range to a UTF-16 range.
    ///
    /// # Arguments
    /// * `range` - Byte range.
    ///
    /// # Returns
    /// The UTF-16 range.
    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }

    /// Picks the range an edit applies to.
    ///
    /// # Arguments
    /// * `range` - Explicit byte range, if any.
    ///
    /// # Returns
    /// The explicit range, else the composition, else the selection.
    fn effective_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        let range = range
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        self.clamp(range.start)..self.clamp(range.end.max(range.start))
    }

    /// Clamps an offset to the text and down to a char boundary.
    ///
    /// # Arguments
    /// * `offset` - Byte offset.
    ///
    /// # Returns
    /// A valid char boundary.
    fn clamp(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// Captures the text and selection.
    ///
    /// # Returns
    /// The snapshot.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            selection: self.selection.clone(),
        }
    }

    /// Records the current state for undo and clears redo.
    fn push_undo(&mut self) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(self.snapshot());
        self.redo.clear();
    }

    /// Restores a snapshot.
    ///
    /// # Arguments
    /// * `snapshot` - The state to restore.
    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.selection = snapshot.selection;
        self.reversed = false;
        self.marked = None;
    }
}

/// Replaces line breaks with spaces.
///
/// # Arguments
/// * `text` - Any text.
///
/// # Returns
/// The text on a single line.
fn single_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_and_backspace_respect_graphemes() {
        let mut edit = LineEdit::new("e👍🏽");
        assert_eq!(edit.cursor(), edit.text().len());
        let previous = edit.previous_boundary(edit.cursor());
        assert_eq!(previous, 1);
        edit.select_to(previous);
        edit.replace(None, "");
        assert_eq!(edit.text(), "e");
    }

    #[test]
    fn selection_flips_direction() {
        let mut edit = LineEdit::new("hello");
        edit.move_to(2);
        edit.select_to(4);
        assert_eq!(edit.selection(), 2..4);
        edit.select_to(0);
        assert_eq!(edit.selection(), 0..2);
        assert!(edit.is_reversed());
        assert_eq!(edit.cursor(), 0);
    }

    #[test]
    fn utf16_conversions_round_trip() {
        let edit = LineEdit::new("a🙂漢");
        assert_eq!(edit.to_utf16(edit.text().len()), 4);
        assert_eq!(edit.from_utf16(3), 5);
        assert_eq!(edit.range_from_utf16(&(1..3)), 1..5);
        assert_eq!(edit.range_to_utf16(&(1..8)), 1..4);
        assert_eq!(edit.from_utf16(99), edit.text().len());
    }

    #[test]
    fn ime_composition_then_commit() {
        let mut edit = LineEdit::new("AZ");
        edit.move_to(1);
        edit.replace_and_mark(None, "ni", Some(2..2));
        assert_eq!(edit.text(), "AniZ");
        assert_eq!(edit.marked(), Some(1..3));
        edit.replace(None, "你");
        assert_eq!(edit.text(), "A你Z");
        assert_eq!(edit.marked(), None);
        assert_eq!(edit.cursor(), 4);
    }

    #[test]
    fn words_and_newlines() {
        let mut edit = LineEdit::new("npm run dev");
        assert_eq!(edit.previous_word(edit.cursor()), 8);
        assert_eq!(edit.next_word(0), 3);
        edit.replace(None, "\nx");
        assert_eq!(edit.text(), "npm run dev x");
    }

    #[test]
    fn undo_and_redo() {
        let mut edit = LineEdit::new("");
        edit.replace(None, "a");
        edit.replace(None, "b");
        assert!(edit.undo());
        assert_eq!(edit.text(), "a");
        assert!(edit.redo());
        assert_eq!(edit.text(), "ab");
        assert!(edit.undo() && edit.undo());
        assert!(!edit.undo());
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn offsets_are_clamped_to_char_boundaries() {
        let mut edit = LineEdit::new("é");
        edit.move_to(1);
        assert_eq!(edit.cursor(), 0);
        edit.move_to(50);
        assert_eq!(edit.cursor(), 2);
    }
}
