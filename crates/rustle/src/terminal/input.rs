use std::ops::Range;

use gpui::{App, Bounds, Entity, InputHandler, Pixels, Point, UTF16Selection, Window, point};

use super::pane::TerminalPane;

pub struct TerminalInputHandler {
    pane: Entity<TerminalPane>,
    anchor: Bounds<Pixels>,
}

impl TerminalInputHandler {
    /// Creates the input handler that feeds typed and composed text to a pane.
    ///
    /// # Arguments
    /// * `pane` - The pane receiving text.
    /// * `anchor` - The cursor cell, where the IME candidate window opens.
    ///
    /// # Returns
    /// The handler.
    pub fn new(pane: Entity<TerminalPane>, anchor: Bounds<Pixels>) -> Self {
        Self { pane, anchor }
    }

    /// Returns the composition text, if any.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The marked text.
    fn marked(&self, cx: &App) -> Option<String> {
        self.pane.read(cx).ime().map(|ime| ime.text.clone())
    }

    /// Tells whether the command editor receives the input.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// True while the editor is shown.
    fn editing(&self, cx: &App) -> bool {
        self.pane.read(cx).editor_active()
    }
}

/// Slices a string by a UTF-16 range.
///
/// # Arguments
/// * `text` - The string.
/// * `range` - The range in UTF-16 code units.
///
/// # Returns
/// The characters inside the range.
fn utf16_slice(text: &str, range: &Range<usize>) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let end = range.end.min(units.len());
    let start = range.start.min(end);
    String::from_utf16_lossy(&units[start..end])
}

impl InputHandler for TerminalInputHandler {
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        if self.editing(cx) {
            return Some(self.pane.read(cx).editor_selection());
        }
        let range = self
            .pane
            .read(cx)
            .ime()
            .map_or(0..0, |ime| ime.selection.clone());
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        if self.editing(cx) {
            return self.pane.read(cx).editor_marked();
        }
        self.marked(cx).map(|text| 0..text.encode_utf16().count())
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        if self.editing(cx) {
            let (text, range) = self.pane.read(cx).editor_text(range_utf16);
            *adjusted_range = Some(range);
            return Some(text);
        }
        let text = self.marked(cx).unwrap_or_default();
        let length = text.encode_utf16().count();
        let range = range_utf16.start.min(length)..range_utf16.end.min(length);
        *adjusted_range = Some(range.clone());
        Some(utf16_slice(&text, &range))
    }

    fn replace_text_in_range(
        &mut self,
        replacement_range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let editing = self.editing(cx);
        self.pane.update(cx, |pane, cx| {
            if editing {
                pane.editor_replace(replacement_range, text, cx);
            } else {
                pane.commit_text(text, cx);
            }
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let editing = self.editing(cx);
        self.pane.update(cx, |pane, cx| {
            if editing {
                pane.editor_mark(range_utf16, new_text, new_selected_range, cx);
            } else {
                pane.set_marked_text(new_text, new_selected_range, cx);
            }
        });
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut App) {
        let editing = self.editing(cx);
        self.pane.update(cx, |pane, cx| {
            if editing {
                pane.editor_unmark(cx);
            } else {
                pane.unmark_text(cx);
            }
        });
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        if self.editing(cx) {
            return self.pane.read(cx).editor_bounds(&range_utf16);
        }
        let offset = self.anchor.size.width * range_utf16.start as f32;
        Some(Bounds::new(
            point(self.anchor.left() + offset, self.anchor.top()),
            self.anchor.size,
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        let pane = self.pane.read(cx);
        if pane.editor_active() {
            pane.editor_index_at(point)
        } else {
            None
        }
    }

    fn apple_press_and_hold_enabled(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_ranges_cover_surrogate_pairs() {
        assert_eq!(utf16_slice("a🦀b", &(1..3)), "🦀");
        assert_eq!(utf16_slice("にほん", &(1..9)), "ほん");
        assert_eq!(utf16_slice("", &(0..4)), "");
    }
}
