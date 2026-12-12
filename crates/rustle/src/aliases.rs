use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Global};
use rustle_alias::{
    Alias, AliasFs, FsError, RcState, RcStatus, RcTarget, load, rc_status, rc_targets,
};
use rustle_editor::complete::{CommandEntry, Commands, Kind};
use rustle_pty::{home_dir, user_shell};
use rustle_shell::ShellMetadata;
use rustle_store::FileAliasFs;

#[derive(Debug, Clone, Default)]
pub struct AliasBook {
    aliases: Arc<[Alias]>,
    error: Option<FsError>,
}

impl Global for AliasBook {}

impl AliasBook {
    /// Returns the aliases Rustle manages, as last read from the alias file.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The aliases, empty before the first read.
    pub fn aliases(cx: &App) -> Arc<[Alias]> {
        cx.try_global::<Self>()
            .map(|book| Arc::clone(&book.aliases))
            .unwrap_or_default()
    }

    /// Returns why the alias file could not be read the last time.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    ///
    /// # Returns
    /// The error, or `None` when the last read worked.
    pub fn error(cx: &App) -> Option<FsError> {
        cx.try_global::<Self>().and_then(|book| book.error.clone())
    }

    /// Replaces the snapshot with what a read or a write found, which makes every pane rebuild its index.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `aliases` - The aliases now in the file.
    pub fn set(cx: &mut App, aliases: Vec<Alias>) {
        Self::store(cx, Some(aliases), None);
    }

    /// Stores a snapshot when it differs from the current one.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `aliases` - The new aliases, or `None` to keep the current ones.
    /// * `error` - The read error, if any.
    fn store(cx: &mut App, aliases: Option<Vec<Alias>>, error: Option<FsError>) {
        let current = cx.try_global::<Self>().cloned().unwrap_or_default();
        let aliases: Arc<[Alias]> = match aliases {
            Some(aliases) => aliases.into(),
            None => current.aliases,
        };
        let book = Self { aliases, error };
        if cx
            .try_global::<Self>()
            .is_some_and(|current| *current.aliases == *book.aliases && current.error == book.error)
        {
            return;
        }
        cx.set_global(book);
    }

    /// Rereads the alias file off the main thread; an unreadable file keeps the last snapshot.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    pub fn reload(cx: &mut App) {
        let home = home_dir();
        cx.spawn(async move |cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load(&FileAliasFs, &home) })
                .await;
            cx.update(|cx| match loaded {
                Ok(file) => Self::set(cx, file.aliases().into_iter().cloned().collect()),
                Err(error) => Self::store(cx, None, Some(error)),
            });
        })
        .detach();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RcEntry {
    pub target: RcTarget,
    pub status: Result<RcStatus, FsError>,
}

impl RcEntry {
    /// Returns the file's state when it could be read.
    ///
    /// # Returns
    /// The state, or `None` after a read error.
    pub fn state(&self) -> Option<RcState> {
        self.status.as_ref().ok().map(|status| status.state)
    }
}

/// Returns the user's own `ZDOTDIR`, ignoring an empty value.
///
/// # Returns
/// The folder zsh reads `.zshrc` from, when it is not the home folder.
pub fn user_zdotdir() -> Option<PathBuf> {
    std::env::var_os("ZDOTDIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Tells whether the user's login shell is bash.
///
/// # Returns
/// True when the passwd entry names a shell called `bash`.
pub fn bash_login() -> bool {
    user_shell().file_name().is_some_and(|name| name == "bash")
}

/// Reads the startup files to offer and how each one loads the alias file.
///
/// # Arguments
/// * `fs` - The file system.
/// * `home` - The home folder.
/// * `zdotdir` - The user's `ZDOTDIR`, when set.
/// * `bash_login` - Whether the login shell is bash.
///
/// # Returns
/// One entry per file, zsh first, each with its state or its read error.
pub fn read_rc(
    fs: &dyn AliasFs,
    home: &Path,
    zdotdir: Option<&Path>,
    bash_login: bool,
) -> Vec<RcEntry> {
    rc_targets(fs, home, zdotdir, bash_login)
        .into_iter()
        .map(|target| RcEntry {
            status: rc_status(fs, &target),
            target,
        })
        .collect()
}

/// Installs the alias snapshot and reads the alias file for the first time.
///
/// # Arguments
/// * `cx` - Application context.
pub fn init(cx: &mut App) {
    cx.set_global(AliasBook::default());
    AliasBook::reload(cx);
}

/// Adds the managed aliases to what the shell reported, the managed definition winning on a shared name.
///
/// # Arguments
/// * `metadata` - The shell's latest metadata.
/// * `managed` - The aliases Rustle manages.
///
/// # Returns
/// The metadata with the managed aliases included.
pub fn with_managed(metadata: &ShellMetadata, managed: &[Alias]) -> ShellMetadata {
    let mut merged = metadata.clone();
    if managed.is_empty() {
        return merged;
    }
    let names: HashMap<&str, &Alias> = managed
        .iter()
        .map(|alias| (alias.name.as_str(), alias))
        .collect();
    merged
        .aliases
        .retain(|(name, _)| !names.contains_key(name.as_str()));
    merged.aliases.extend(
        managed
            .iter()
            .map(|alias| (alias.name.clone(), alias.value.clone())),
    );
    merged
}

/// Shows a managed alias's description, when it has one, instead of its command.
///
/// # Arguments
/// * `commands` - The names built from the merged metadata.
/// * `managed` - The aliases Rustle manages.
///
/// # Returns
/// The names with the descriptions as detail.
pub fn described(commands: Commands, managed: &[Alias]) -> Commands {
    let descriptions: HashMap<&str, &str> = managed
        .iter()
        .filter_map(|alias| Some((alias.name.as_str(), alias.description.as_deref()?)))
        .collect();
    if descriptions.is_empty() {
        return commands;
    }
    let entries = commands
        .entries()
        .iter()
        .map(|entry| match descriptions.get(entry.name.as_str()) {
            Some(description) if entry.kind == Kind::Alias => CommandEntry {
                detail: Some((*description).to_string()),
                ..entry.clone()
            },
            _ => entry.clone(),
        })
        .collect();
    Commands::from_entries(entries)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rustle_shell::{CommandIndex, PathScanner};

    use super::*;

    struct NoPath;

    impl PathScanner for NoPath {
        fn executables(&self, _: &Path) -> Vec<String> {
            Vec::new()
        }

        fn is_directory(&self, _: &Path) -> bool {
            false
        }
    }

    fn shell_metadata() -> ShellMetadata {
        ShellMetadata {
            aliases: vec![
                ("ll".to_string(), "ls -l".to_string()),
                ("gs".to_string(), "git status --short".to_string()),
            ],
            builtins: vec!["cd".to_string()],
            ..ShellMetadata::default()
        }
    }

    fn managed() -> Vec<Alias> {
        vec![
            Alias::new("gs", "git status", Some("Short status")),
            Alias::new("deploy", "make deploy", None),
            Alias::new("cd", "cd -P", Some("Physical cd")),
        ]
    }

    #[test]
    fn managed_aliases_join_the_shell_ones_and_win_on_a_shared_name() {
        let merged = with_managed(&shell_metadata(), &managed());
        assert_eq!(
            merged.aliases,
            vec![
                ("ll".to_string(), "ls -l".to_string()),
                ("gs".to_string(), "git status".to_string()),
                ("deploy".to_string(), "make deploy".to_string()),
                ("cd".to_string(), "cd -P".to_string()),
            ]
        );
        assert_eq!(with_managed(&shell_metadata(), &[]), shell_metadata());
    }

    #[test]
    fn lint_knows_a_managed_alias_before_the_shell_reports_it() {
        let merged = with_managed(&shell_metadata(), &managed());
        let index = CommandIndex::new(&merged, &NoPath);
        assert!(index.knows("deploy"));
        assert!(!CommandIndex::new(&shell_metadata(), &NoPath).knows("deploy"));
    }

    #[test]
    fn completion_shows_the_description_or_else_the_command() {
        let managed = managed();
        let commands = described(
            Commands::new(&with_managed(&shell_metadata(), &managed), &NoPath),
            &managed,
        );
        let detail = |name: &str| {
            commands
                .entries()
                .iter()
                .find(|entry| entry.name == name)
                .map(|entry| (entry.kind, entry.detail.clone()))
        };
        assert_eq!(
            detail("gs"),
            Some((Kind::Alias, Some("Short status".to_string())))
        );
        assert_eq!(
            detail("deploy"),
            Some((Kind::Alias, Some("make deploy".to_string())))
        );
        assert_eq!(detail("ll"), Some((Kind::Alias, Some("ls -l".to_string()))));
        assert_eq!(
            detail("cd"),
            Some((Kind::Alias, Some("Physical cd".to_string())))
        );
    }
}
