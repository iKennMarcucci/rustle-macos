use std::path::{Path, PathBuf};

use rustle_alias::{RcRemoval, remove_rc_lines};
use rustle_core::format;
use rustle_core::i18n::{Language, LanguagePreference, Text, text};
use rustle_core::ports::SystemPreferences;
use rustle_macos::MacSystemPreferences;
use rustle_pty::home_dir;
use rustle_store::{FileAliasFs, PurgeReport, purge};

use crate::aliases::user_zdotdir;
use crate::terminal::state_root_in;

pub const FLAG: &str = "--purge-all-data";
const CONFIG_DIR: &str = ".config/rustle";
const LOGS_DIR: &str = "Library/Logs/Rustle";

#[derive(Debug, Clone, Default)]
pub struct PurgeOutcome {
    pub lines: Vec<RcRemoval>,
    pub files: PurgeReport,
}

impl PurgeOutcome {
    /// Tells whether anything could not be removed or edited.
    ///
    /// # Returns
    /// True when a folder or a startup file was left as it was by an error.
    pub fn failed(&self) -> bool {
        !self.files.failed.is_empty()
            || self
                .lines
                .iter()
                .any(|line| matches!(line, RcRemoval::Failed(_)))
    }
}

/// Lists every place Rustle keeps files under a home folder.
///
/// # Arguments
/// * `home` - The home folder.
///
/// # Returns
/// The state root, the config folder and the logs folder.
pub fn paths(home: &Path) -> Vec<PathBuf> {
    vec![
        state_root_in(home),
        home.join(CONFIG_DIR),
        home.join(LOGS_DIR),
    ]
}

/// Takes Rustle's line out of the startup files, then removes every place Rustle keeps files.
///
/// # Arguments
/// * `home` - The home folder.
/// * `zdotdir` - The user's `ZDOTDIR`, when set.
///
/// # Returns
/// What was edited, kept, removed and what could not be.
pub fn purge_home_in(home: &Path, zdotdir: Option<&Path>) -> PurgeOutcome {
    let lines = remove_rc_lines(&FileAliasFs, home, zdotdir);
    let files = purge(&paths(home));
    PurgeOutcome { lines, files }
}

/// Purges the user's own home folder.
///
/// # Returns
/// What was edited, kept, removed and what could not be.
pub fn purge_home() -> PurgeOutcome {
    purge_home_in(&home_dir(), user_zdotdir().as_deref())
}

/// Describes a purge line by line.
///
/// # Arguments
/// * `language` - The display language.
/// * `outcome` - The purge's outcome.
///
/// # Returns
/// One line per startup file and per path, then the space freed.
pub fn describe(language: Language, outcome: &PurgeOutcome) -> Vec<String> {
    let mut lines: Vec<String> = outcome
        .lines
        .iter()
        .map(|line| match line {
            RcRemoval::Removed(path) => format::rc_line_removed(language, &path.to_string_lossy()),
            RcRemoval::KeptManual(path) => format::rc_line_kept(language, &path.to_string_lossy()),
            RcRemoval::Failed(error) => {
                format::rc_line_not_removed(language, &error.path.to_string_lossy(), &error.message)
            }
        })
        .collect();
    let report = &outcome.files;
    lines.extend(
        report
            .removed
            .iter()
            .map(|(path, bytes)| format::removed(language, &path.to_string_lossy(), *bytes))
            .chain(report.failed.iter().map(|(path, reason)| {
                format::not_removed(language, &path.to_string_lossy(), reason)
            })),
    );
    if !report.removed.is_empty() || !report.failed.is_empty() {
        lines.push(format::freed(language, report.bytes_freed()));
    } else if lines.is_empty() {
        lines.push(text(language, Text::NothingToRemove).to_string());
    }
    lines
}

/// Runs `rustle --purge-all-data`: removes Rustle's files and lines and prints what happened.
///
/// # Returns
/// The exit status: 0 when everything went, 1 when something could not be removed.
pub fn run_cli() -> i32 {
    let language = LanguagePreference::System.resolve(&MacSystemPreferences.preferred_languages());
    let outcome = purge_home();
    for line in describe(language, &outcome) {
        println!("{line}");
    }
    i32::from(outcome.failed())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use rustle_alias::RC_LINE;

    use super::*;

    fn fresh_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("rustle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn purging_a_home_removes_every_rustle_folder_and_reports_it() {
        let home = fresh_home("purge");
        let places = paths(&home);
        assert!(places[0].ends_with("Library/Application Support/io.github.ikennmarcucci.Rustle"));
        std::fs::create_dir_all(places[0].join("sessions")).unwrap();
        std::fs::write(places[0].join("index.sqlite"), vec![7u8; 3072]).unwrap();
        std::fs::create_dir_all(&places[1]).unwrap();
        std::fs::write(home.join("keep.txt"), "mine").unwrap();
        let outcome = purge_home_in(&home, None);
        assert_eq!(outcome.files.removed.len(), 2);
        assert!(!outcome.failed());
        assert!(places.iter().all(|place| !place.exists()));
        assert!(home.join("keep.txt").exists());
        let lines = describe(Language::En, &outcome);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("Removed "));
        assert_eq!(lines[2], "Freed 3 KB");
        let again = describe(Language::Es, &purge_home_in(&home, None));
        assert_eq!(again, vec!["No hay nada que borrar".to_string()]);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn purging_takes_rustles_line_out_and_leaves_the_users_own() {
        let home = fresh_home("purge-rc");
        let zshrc = "export A=1\n";
        std::fs::write(home.join(".zshrc"), format!("{zshrc}{RC_LINE}\n")).unwrap();
        let bashrc = ". \"$HOME/.config/rustle/aliases.sh\"\n";
        std::fs::write(home.join(".bashrc"), bashrc).unwrap();
        std::fs::create_dir_all(home.join(CONFIG_DIR)).unwrap();
        std::fs::write(home.join(CONFIG_DIR).join("aliases.sh"), "alias a='b'\n").unwrap();
        let outcome = purge_home_in(&home, None);
        assert!(!outcome.failed());
        assert_eq!(std::fs::read_to_string(home.join(".zshrc")).unwrap(), zshrc);
        assert_eq!(
            std::fs::read_to_string(home.join(".bashrc")).unwrap(),
            bashrc
        );
        assert!(!home.join(CONFIG_DIR).exists());
        let lines = describe(Language::En, &outcome);
        assert!(lines[0].starts_with("Removed Rustle's line from "));
        assert!(lines[0].ends_with(".zshrc"));
        assert!(lines[1].starts_with("Left your own line in "));
        assert!(lines.last().unwrap().starts_with("Freed "));
        let again = describe(Language::En, &purge_home_in(&home, None));
        assert_eq!(again.len(), 1);
        assert!(again[0].starts_with("Left your own line in "));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_startup_file_that_cannot_be_edited_fails_the_purge() {
        let outcome = PurgeOutcome {
            lines: vec![RcRemoval::Failed(rustle_alias::FsError {
                path: PathBuf::from("/x/.zshrc"),
                kind: rustle_alias::FsErrorKind::Denied,
                message: "denied".into(),
            })],
            files: PurgeReport::default(),
        };
        assert!(outcome.failed());
        assert_eq!(
            describe(Language::Es, &outcome),
            vec!["No se pudo quitar la línea de Rustle de /x/.zshrc: denied".to_string()]
        );
    }
}
