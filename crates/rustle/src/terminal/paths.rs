use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use rustle_shell::PathScanner;

const EXECUTABLE_BITS: u32 = 0o111;

struct Listing {
    modified: SystemTime,
    names: Vec<String>,
}

#[derive(Default)]
pub struct PathCache {
    listings: Mutex<HashMap<PathBuf, Listing>>,
}

impl PathScanner for PathCache {
    fn executables(&self, directory: &Path) -> Vec<String> {
        let Ok(modified) = fs::metadata(directory).and_then(|metadata| metadata.modified()) else {
            return Vec::new();
        };
        let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(listing) = listings.get(directory)
            && listing.modified == modified
        {
            return listing.names.clone();
        }
        let names = read_executables(directory);
        listings.insert(
            directory.to_path_buf(),
            Listing {
                modified,
                names: names.clone(),
            },
        );
        names
    }

    fn is_directory(&self, path: &Path) -> bool {
        path.is_dir()
    }
}

/// Lists the executable files of a folder, following symbolic links.
///
/// # Arguments
/// * `directory` - The folder.
///
/// # Returns
/// File names with an execute bit; empty when the folder cannot be read.
fn read_executables(directory: &Path) -> Vec<String> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            fs::metadata(entry.path()).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & EXECUTABLE_BITS != 0
            })
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names
    }

    #[test]
    fn listings_are_cached_until_the_folder_changes() {
        let folder = std::env::temp_dir().join(format!("rustle-paths-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let tool = folder.join("tool");
        fs::write(&tool, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(folder.join("notes.txt"), "x").unwrap();
        fs::create_dir_all(folder.join("sub")).unwrap();
        std::os::unix::fs::symlink(&tool, folder.join("link")).unwrap();
        let cache = PathCache::default();
        assert_eq!(sorted(cache.executables(&folder)), vec!["link", "tool"]);
        fs::write(folder.join("readme"), "x").unwrap();
        let other = folder.join("other");
        fs::write(&other, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            sorted(cache.executables(&folder)),
            vec!["link", "other", "tool"]
        );
        assert!(cache.is_directory(&folder.join("sub")));
        assert!(!cache.is_directory(&tool));
        assert!(cache.executables(&folder.join("missing")).is_empty());
        fs::remove_dir_all(&folder).unwrap();
    }
}
