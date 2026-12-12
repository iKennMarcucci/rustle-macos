use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Global};
use rustle_alias::{Alias, load};
use rustle_editor::complete::{CommandEntry, Commands, Kind};
use rustle_pty::home_dir;
use rustle_shell::ShellMetadata;
use rustle_store::FileAliasFs;

#[derive(Debug, Clone, Default)]
pub struct AliasBook {
    aliases: Arc<[Alias]>,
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

    /// Replaces the snapshot when it differs, which makes every pane rebuild its index.
    ///
    /// # Arguments
    /// * `cx` - Application context.
    /// * `aliases` - The aliases now in the file.
    pub fn set(cx: &mut App, aliases: Vec<Alias>) {
        if cx
            .try_global::<Self>()
            .is_some_and(|book| *book.aliases == aliases[..])
        {
            return;
        }
        cx.set_global(Self {
            aliases: aliases.into(),
        });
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
            if let Ok(file) = loaded {
                let aliases = file.aliases().into_iter().cloned().collect();
                cx.update(|cx| Self::set(cx, aliases));
            }
        })
        .detach();
    }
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
