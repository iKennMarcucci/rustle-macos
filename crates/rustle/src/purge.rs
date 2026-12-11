use std::path::{Path, PathBuf};

use rustle_core::format;
use rustle_core::i18n::{Language, LanguagePreference, Text, text};
use rustle_core::ports::SystemPreferences;
use rustle_macos::MacSystemPreferences;
use rustle_pty::home_dir;
use rustle_store::{PurgeReport, purge};

use crate::terminal::state_root_in;

pub const FLAG: &str = "--purge-all-data";
const CONFIG_DIR: &str = ".config/rustle";
const LOGS_DIR: &str = "Library/Logs/Rustle";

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

/// Removes every place Rustle keeps files under the user's home folder.
///
/// # Returns
/// What was removed and what could not be.
pub fn purge_home() -> PurgeReport {
    purge(&paths(&home_dir()))
}

/// Describes a purge line by line.
///
/// # Arguments
/// * `language` - The display language.
/// * `report` - The purge's outcome.
///
/// # Returns
/// One line per path removed or kept, then the space freed.
pub fn describe(language: Language, report: &PurgeReport) -> Vec<String> {
    let mut lines: Vec<String> =
        report
            .removed
            .iter()
            .map(|(path, bytes)| format::removed(language, &path.to_string_lossy(), *bytes))
            .chain(report.failed.iter().map(|(path, reason)| {
                format::not_removed(language, &path.to_string_lossy(), reason)
            }))
            .collect();
    if report.removed.is_empty() && report.failed.is_empty() {
        lines.push(text(language, Text::NothingToRemove).to_string());
    } else {
        lines.push(format::freed(language, report.bytes_freed()));
    }
    lines
}

/// Runs `rustle --purge-all-data`: removes Rustle's files and prints what happened.
///
/// # Returns
/// The exit status: 0 when everything went, 1 when something could not be removed.
pub fn run_cli() -> i32 {
    let language = LanguagePreference::System.resolve(&MacSystemPreferences.preferred_languages());
    let report = purge_home();
    for line in describe(language, &report) {
        println!("{line}");
    }
    i32::from(!report.failed.is_empty())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn purging_a_home_removes_every_rustle_folder_and_reports_it() {
        let home = std::env::temp_dir().join(format!("rustle-purge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let places = paths(&home);
        assert!(places[0].ends_with("Library/Application Support/io.github.ikennmarcucci.Rustle"));
        std::fs::create_dir_all(places[0].join("sessions")).unwrap();
        std::fs::write(places[0].join("index.sqlite"), vec![7u8; 3072]).unwrap();
        std::fs::create_dir_all(&places[1]).unwrap();
        std::fs::write(home.join("keep.txt"), "mine").unwrap();
        let report = purge(&places);
        assert_eq!(report.removed.len(), 2);
        assert!(report.failed.is_empty());
        assert!(places.iter().all(|place| !place.exists()));
        assert!(home.join("keep.txt").exists());
        let lines = describe(Language::En, &report);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("Removed "));
        assert_eq!(lines[2], "Freed 3 KB");
        let again = describe(Language::Es, &purge(&places));
        assert_eq!(again, vec!["No hay nada que borrar".to_string()]);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
