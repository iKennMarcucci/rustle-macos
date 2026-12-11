use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use crate::metadata::ShellMetadata;
use crate::syntax::CommandWord;

pub trait PathScanner {
    /// Lists the executable file names in one `PATH` directory.
    ///
    /// # Arguments
    /// * `directory` - An absolute directory.
    ///
    /// # Returns
    /// File names, empty when the directory cannot be read.
    fn executables(&self, directory: &Path) -> Vec<String>;

    /// Tells whether a path names a directory.
    ///
    /// # Arguments
    /// * `path` - The path.
    ///
    /// # Returns
    /// True for an existing directory.
    fn is_directory(&self, path: &Path) -> bool;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandIndex {
    defined: HashSet<String>,
    executables: HashSet<String>,
    suffixes: HashSet<String>,
    auto_cd: bool,
}

impl CommandIndex {
    /// Collects every name the shell can run: aliases, functions, builtins, reserved words and `PATH` executables.
    ///
    /// # Arguments
    /// * `metadata` - The latest metadata from the shell.
    /// * `scanner` - Reads the `PATH` directories.
    ///
    /// # Returns
    /// The index.
    pub fn new(metadata: &ShellMetadata, scanner: &dyn PathScanner) -> Self {
        let defined = metadata
            .aliases
            .iter()
            .map(|(name, _)| name)
            .chain(&metadata.functions)
            .chain(&metadata.builtins)
            .chain(&metadata.reserved)
            .cloned()
            .collect();
        let mut seen = HashSet::new();
        let executables = metadata
            .path
            .split(':')
            .filter(|directory| directory.starts_with('/') && seen.insert(*directory))
            .flat_map(|directory| scanner.executables(Path::new(directory)))
            .map(|name| name.to_lowercase())
            .collect();
        Self {
            defined,
            executables,
            suffixes: metadata.suffix_aliases.iter().cloned().collect(),
            auto_cd: metadata.option("autocd"),
        }
    }

    /// Tells whether the shell can run a command name without looking at the filesystem again.
    ///
    /// # Arguments
    /// * `name` - The unquoted command word.
    ///
    /// # Returns
    /// True for a defined name, a `PATH` executable (case-insensitive, as macOS volumes are) or a zsh suffix alias.
    pub fn knows(&self, name: &str) -> bool {
        self.defined.contains(name)
            || self.executables.contains(&name.to_lowercase())
            || name
                .rsplit_once('.')
                .is_some_and(|(stem, suffix)| !stem.is_empty() && self.suffixes.contains(suffix))
    }

    /// Finds command words the shell would not find.
    ///
    /// # Arguments
    /// * `commands` - Command words from the analysis.
    /// * `cursor` - The caret; the word it touches is being typed and is skipped.
    /// * `cwd` - The shell's directory, for `autocd`.
    /// * `scanner` - Checks directories for `autocd`.
    ///
    /// # Returns
    /// Ranges of unknown command words.
    pub fn unknown(
        &self,
        commands: &[CommandWord],
        cursor: Option<usize>,
        cwd: Option<&Path>,
        scanner: &dyn PathScanner,
    ) -> Vec<Range<usize>> {
        commands
            .iter()
            .filter(|word| cursor.is_none_or(|at| at < word.range.start || at > word.range.end))
            .filter(|word| {
                word.name
                    .as_deref()
                    .is_some_and(|name| !self.runs(name, cwd, scanner))
            })
            .map(|word| word.range.clone())
            .collect()
    }

    /// Tells whether a command name would run.
    ///
    /// # Arguments
    /// * `name` - The unquoted command word.
    /// * `cwd` - The shell's directory.
    /// * `scanner` - Checks directories for `autocd`.
    ///
    /// # Returns
    /// True for paths, known names and, with `autocd`, directories.
    fn runs(&self, name: &str, cwd: Option<&Path>, scanner: &dyn PathScanner) -> bool {
        name.contains('/')
            || self.knows(name)
            || (self.auto_cd
                && (name == "~" || cwd.is_some_and(|cwd| scanner.is_directory(&cwd.join(name)))))
    }
}
