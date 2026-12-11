use crate::buffer::{Buffer, Motion};
use crate::history::{History, Walk};

#[derive(Debug, Clone, Default)]
pub struct Editor {
    buffer: Buffer,
    walk: Walk,
}

impl Editor {
    /// Creates an empty editor.
    ///
    /// # Returns
    /// The editor.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the buffer.
    ///
    /// # Returns
    /// The text, selection and composition.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// Returns the buffer for editing.
    ///
    /// # Returns
    /// The mutable buffer.
    pub fn buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffer
    }

    /// Moves up a line, or to the previous history entry from the first line.
    ///
    /// # Arguments
    /// * `history` - The session history.
    /// * `extend` - True to extend the selection instead.
    pub fn up(&mut self, history: &History, extend: bool) {
        if !extend
            && self.buffer.on_first_line()
            && let Some(entry) = self.walk.back(history, self.buffer.text())
        {
            self.buffer.set_text(&entry);
            return;
        }
        self.buffer.move_to(Motion::Up, extend);
    }

    /// Moves down a line, or to the next history entry from the last line.
    ///
    /// # Arguments
    /// * `history` - The session history.
    /// * `extend` - True to extend the selection instead.
    pub fn down(&mut self, history: &History, extend: bool) {
        if !extend
            && self.buffer.on_last_line()
            && let Some(entry) = self.walk.forward(history)
        {
            self.buffer.set_text(&entry);
            return;
        }
        self.buffer.move_to(Motion::Down, extend);
    }

    /// Puts a history search result in the editor.
    ///
    /// # Arguments
    /// * `text` - The accepted entry.
    pub fn accept(&mut self, text: &str) {
        self.walk.reset();
        self.buffer.set_text(text);
    }

    /// Empties the editor and records the text in the history.
    ///
    /// # Arguments
    /// * `history` - The session history.
    ///
    /// # Returns
    /// The submitted text.
    pub fn submit(&mut self, history: &mut History) -> String {
        let text = self.buffer.take();
        history.push(&text);
        self.walk.reset();
        text
    }
}
