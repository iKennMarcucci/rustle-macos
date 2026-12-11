use crate::buffer::{Buffer, Motion};
use crate::history::{History, Search, Walk};

#[derive(Debug, Clone, Default)]
struct Finder {
    search: Search,
    query: Buffer,
}

#[derive(Debug, Clone, Default)]
pub struct Editor {
    buffer: Buffer,
    walk: Walk,
    finder: Option<Finder>,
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

    /// Returns the buffer that takes typing: the search query while searching, else the command text.
    ///
    /// # Returns
    /// The focused buffer.
    pub fn input(&self) -> &Buffer {
        self.finder
            .as_ref()
            .map_or(&self.buffer, |finder| &finder.query)
    }

    /// Returns the buffer that takes typing, for editing.
    ///
    /// # Returns
    /// The focused buffer.
    pub fn input_mut(&mut self) -> &mut Buffer {
        match &mut self.finder {
            Some(finder) => &mut finder.query,
            None => &mut self.buffer,
        }
    }

    /// Opens the history search, starting from the command text when it is one line.
    ///
    /// # Arguments
    /// * `history` - The session history.
    pub fn open_search(&mut self, history: &History) {
        let mut query = Buffer::new();
        let text = self.buffer.text();
        if !text.contains('\n') {
            query.set_text(text);
            query.select_all();
        }
        let mut search = Search::new(history);
        search.sync(history, query.text());
        self.finder = Some(Finder { search, query });
    }

    /// Tells whether the history search is open.
    ///
    /// # Returns
    /// True while searching.
    pub fn searching(&self) -> bool {
        self.finder.is_some()
    }

    /// Returns the history search, with its matches brought up to date with the query and history.
    ///
    /// # Arguments
    /// * `history` - The session history.
    ///
    /// # Returns
    /// The search and its query, or `None` when closed.
    pub fn search(&mut self, history: &History) -> Option<(&mut Search, &Buffer)> {
        let finder = self.finder.as_mut()?;
        finder.search.sync(history, finder.query.text());
        Some((&mut finder.search, &finder.query))
    }

    /// Closes the history search without touching the command text.
    pub fn close_search(&mut self) {
        self.finder = None;
    }

    /// Closes the history search and puts the selected match in the editor.
    ///
    /// # Arguments
    /// * `history` - The session history.
    ///
    /// # Returns
    /// True when a match replaced the command text.
    pub fn accept_search(&mut self, history: &History) -> bool {
        let entry = self
            .search(history)
            .and_then(|(search, _)| search.current(history))
            .map(str::to_string);
        self.finder = None;
        match entry {
            Some(entry) => {
                self.accept(&entry);
                true
            }
            None => false,
        }
    }

    /// Keeps the history walk on its entry after older entries went in below.
    ///
    /// # Arguments
    /// * `added` - How many entries went in.
    pub fn history_grew(&mut self, added: usize) {
        self.walk.shift(added);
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
        self.finder = None;
        text
    }
}
