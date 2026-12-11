use std::collections::HashSet;

const HISTORY_LIMIT: usize = 10_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    entries: Vec<String>,
    revision: u64,
}

impl History {
    /// Creates an empty history.
    ///
    /// # Returns
    /// The history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a submitted command, skipping blank text and a repeat of the newest entry.
    ///
    /// # Arguments
    /// * `entry` - The command text.
    pub fn push(&mut self, entry: &str) {
        if entry.trim().is_empty() || self.entries.last().is_some_and(|last| last == entry) {
            return;
        }
        self.entries.push(entry.to_string());
        let excess = self.entries.len().saturating_sub(HISTORY_LIMIT);
        self.entries.drain(..excess);
        self.revision += 1;
    }

    /// Puts older commands, such as the shell's saved history, below the recorded ones.
    ///
    /// # Arguments
    /// * `older` - Commands, oldest first.
    ///
    /// # Returns
    /// How many entries went in, which is how far every existing entry moved.
    pub fn prepend(&mut self, older: Vec<String>) -> usize {
        let mut kept: Vec<String> = Vec::with_capacity(older.len());
        for entry in older {
            if !entry.trim().is_empty() && kept.last() != Some(&entry) {
                kept.push(entry);
            }
        }
        if kept.last().is_some() && kept.last() == self.entries.first() {
            kept.pop();
        }
        let room = HISTORY_LIMIT.saturating_sub(self.entries.len());
        let skip = kept.len().saturating_sub(room);
        kept.drain(..skip);
        let added = kept.len();
        if added > 0 {
            kept.append(&mut self.entries);
            self.entries = kept;
            self.revision += 1;
        }
        added
    }

    /// Returns a number that changes whenever entries are added.
    ///
    /// # Returns
    /// The revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Counts the entries.
    ///
    /// # Returns
    /// The number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Tells whether nothing was recorded.
    ///
    /// # Returns
    /// True when there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns an entry, oldest first.
    ///
    /// # Arguments
    /// * `index` - The entry's position.
    ///
    /// # Returns
    /// The command text, if the index exists.
    pub fn get(&self, index: usize) -> Option<&str> {
        self.entries.get(index).map(String::as_str)
    }

    /// Finds the rest of the newest entry that starts with a prefix and is longer than it.
    ///
    /// # Arguments
    /// * `prefix` - The typed text; blank text has no extension.
    ///
    /// # Returns
    /// The text that would follow the prefix, or `None`.
    pub fn extension(&self, prefix: &str) -> Option<&str> {
        if prefix.trim().is_empty() {
            return None;
        }
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.len() > prefix.len() && entry.starts_with(prefix))
            .map(|entry| &entry[prefix.len()..])
    }

    /// Finds entries containing a query, ignoring case, newest first and each text once.
    ///
    /// # Arguments
    /// * `query` - The text to look for; empty matches everything.
    ///
    /// # Returns
    /// Entry indices.
    pub fn matches(&self, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        let mut seen = HashSet::new();
        self.entries
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, entry)| entry.to_lowercase().contains(&query))
            .filter(|(_, entry)| seen.insert(entry.as_str()))
            .map(|(index, _)| index)
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walk {
    index: Option<usize>,
    draft: String,
}

impl Walk {
    /// Steps to the previous entry, saving the draft on the first step.
    ///
    /// # Arguments
    /// * `history` - The history.
    /// * `current` - The editor text, kept as the draft when the walk starts.
    ///
    /// # Returns
    /// The entry to show, or `None` at the oldest entry.
    pub fn back(&mut self, history: &History, current: &str) -> Option<String> {
        let next = match self.index {
            None => history.len().checked_sub(1)?,
            Some(index) => index.checked_sub(1)?,
        };
        if self.index.is_none() {
            self.draft = current.to_string();
        }
        self.index = Some(next);
        history.get(next).map(str::to_string)
    }

    /// Steps to the next entry, or back to the draft past the newest one.
    ///
    /// # Arguments
    /// * `history` - The history.
    ///
    /// # Returns
    /// The text to show, or `None` when not walking.
    pub fn forward(&mut self, history: &History) -> Option<String> {
        let next = self.index? + 1;
        if next < history.len() {
            self.index = Some(next);
            return history.get(next).map(str::to_string);
        }
        self.index = None;
        Some(std::mem::take(&mut self.draft))
    }

    /// Tells whether an entry is shown instead of the draft.
    ///
    /// # Returns
    /// True while walking.
    pub fn active(&self) -> bool {
        self.index.is_some()
    }

    /// Follows the shown entry after older entries went in below it.
    ///
    /// # Arguments
    /// * `added` - How many entries went in.
    pub fn shift(&mut self, added: usize) {
        if let Some(index) = &mut self.index {
            *index += added;
        }
    }

    /// Stops walking and forgets the draft.
    pub fn reset(&mut self) {
        self.index = None;
        self.draft.clear();
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    query: String,
    matches: Vec<usize>,
    selected: usize,
    revision: u64,
}

impl Search {
    /// Starts a search showing every entry, newest first.
    ///
    /// # Arguments
    /// * `history` - The history.
    ///
    /// # Returns
    /// The search.
    pub fn new(history: &History) -> Self {
        let mut search = Self::default();
        search.set_query(history, "");
        search
    }

    /// Returns the query.
    ///
    /// # Returns
    /// The text being searched for.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Changes the query and selects the newest match.
    ///
    /// # Arguments
    /// * `history` - The history.
    /// * `query` - The new query.
    pub fn set_query(&mut self, history: &History, query: &str) {
        self.query = query.to_string();
        self.matches = history.matches(query);
        self.selected = 0;
        self.revision = history.revision();
    }

    /// Re-runs the query when it or the history changed, keeping the selected match when only the history did.
    ///
    /// # Arguments
    /// * `history` - The history.
    /// * `query` - The current query.
    pub fn sync(&mut self, history: &History, query: &str) {
        if self.query != query {
            self.set_query(history, query);
        } else if self.revision != history.revision() {
            let selected = self.selected;
            self.set_query(history, query);
            self.selected = selected.min(self.matches.len().saturating_sub(1));
        }
    }

    /// Returns the matching entry indices, newest first.
    ///
    /// # Returns
    /// The matches.
    pub fn matches(&self) -> &[usize] {
        &self.matches
    }

    /// Returns the position of the selected match.
    ///
    /// # Returns
    /// Zero for the newest match.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Returns the selected entry.
    ///
    /// # Arguments
    /// * `history` - The history.
    ///
    /// # Returns
    /// The command text, if anything matches.
    pub fn current<'a>(&self, history: &'a History) -> Option<&'a str> {
        self.matches
            .get(self.selected)
            .and_then(|index| history.get(*index))
    }

    /// Selects the next older match, staying on the oldest.
    pub fn older(&mut self) {
        if self.selected + 1 < self.matches.len() {
            self.selected += 1;
        }
    }

    /// Selects the next newer match, staying on the newest.
    pub fn newer(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Selects a match by its position, staying within the matches.
    ///
    /// # Arguments
    /// * `position` - Zero for the newest match.
    pub fn select(&mut self, position: usize) {
        self.selected = position.min(self.matches.len().saturating_sub(1));
    }
}
