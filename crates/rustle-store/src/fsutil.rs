use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeReport {
    pub removed: Vec<(PathBuf, u64)>,
    pub failed: Vec<(PathBuf, String)>,
}

impl PurgeReport {
    /// Adds up the bytes freed.
    ///
    /// # Returns
    /// The total size of everything removed.
    pub fn bytes_freed(&self) -> u64 {
        self.removed.iter().map(|(_, bytes)| bytes).sum()
    }
}

/// Measures a file or folder without following links.
///
/// # Arguments
/// * `path` - The file, link or folder.
///
/// # Returns
/// The total size in bytes; unreadable entries count as 0.
pub fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    fs::read_dir(path).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| tree_size(&entry.path()))
            .sum()
    })
}

/// Removes a file, link or folder without following links.
///
/// # Arguments
/// * `path` - What to remove.
///
/// # Errors
/// Returns the I/O error.
pub fn remove_path(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Removes every given path that exists, as `rustle --purge-all-data` does.
///
/// # Arguments
/// * `paths` - Files or folders to remove; missing ones are skipped.
///
/// # Returns
/// What was removed with its size, and what could not be removed with the reason.
pub fn purge(paths: &[PathBuf]) -> PurgeReport {
    let mut report = PurgeReport::default();
    for path in paths {
        if fs::symlink_metadata(path).is_err() {
            continue;
        }
        let bytes = tree_size(path);
        match remove_path(path) {
            Ok(()) => report.removed.push((path.clone(), bytes)),
            Err(error) => report.failed.push((path.clone(), error.to_string())),
        }
    }
    report
}
