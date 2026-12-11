use std::collections::BTreeMap;
use std::path::Path;

use rustle_shell::{PathScanner, ShellMetadata};

use super::Kind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    pub name: String,
    pub kind: Kind,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commands {
    entries: Vec<CommandEntry>,
}

impl Commands {
    /// Collects the names the shell can run, keeping the kind the shell would pick first.
    ///
    /// # Arguments
    /// * `metadata` - The latest metadata from the shell.
    /// * `scanner` - Lists the `PATH` directories.
    ///
    /// # Returns
    /// Aliases (with their value as detail), functions, builtins, reserved words and executables, sorted by name.
    pub fn new(metadata: &ShellMetadata, scanner: &dyn PathScanner) -> Self {
        let mut found: BTreeMap<String, (Kind, Option<String>)> = BTreeMap::new();
        let mut seen = std::collections::HashSet::new();
        for directory in metadata.path.split(':') {
            if !directory.starts_with('/') || !seen.insert(directory) {
                continue;
            }
            for name in scanner.executables(Path::new(directory)) {
                found.entry(name).or_insert((Kind::Command, None));
            }
        }
        let defined = [
            (Kind::Keyword, &metadata.reserved),
            (Kind::Builtin, &metadata.builtins),
            (Kind::Function, &metadata.functions),
        ];
        for (kind, names) in defined {
            for name in names {
                found.insert(name.clone(), (kind, None));
            }
        }
        for (name, value) in &metadata.aliases {
            found.insert(name.clone(), (Kind::Alias, Some(value.clone())));
        }
        Self {
            entries: found
                .into_iter()
                .map(|(name, (kind, detail))| CommandEntry { name, kind, detail })
                .collect(),
        }
    }

    /// Builds a set from explicit entries.
    ///
    /// # Arguments
    /// * `entries` - Names with their kind and detail.
    ///
    /// # Returns
    /// The set, sorted by name with later duplicates dropped.
    pub fn from_entries(mut entries: Vec<CommandEntry>) -> Self {
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        entries.dedup_by(|later, earlier| later.name == earlier.name);
        Self { entries }
    }

    /// Returns every entry in name order.
    ///
    /// # Returns
    /// The entries.
    pub fn entries(&self) -> &[CommandEntry] {
        &self.entries
    }

    /// Tells how many names the set holds.
    ///
    /// # Returns
    /// The count.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Tells whether the set is empty.
    ///
    /// # Returns
    /// True before the shell reported anything.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
