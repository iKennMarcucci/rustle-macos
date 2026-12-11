use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use rustle_editor::complete::{Commands, FileEntry, Sources};
use rustle_editor::specs::{Spec, SpecPack};
use rustle_store::lzfse_decode;

use super::generators::Outputs;

const PACK: &[u8] = include_bytes!("../../../../assets/specs/specs.bin");
const MAX_ENTRIES: usize = 10_000;
const MAX_FOLDERS: usize = 64;

static SPECS: LazyLock<Option<SpecPack>> = LazyLock::new(|| SpecPack::open(PACK, lzfse_decode));

struct Listing {
    modified: SystemTime,
    entries: Arc<Vec<FileEntry>>,
}

#[derive(Default)]
pub struct FileCache {
    listings: Mutex<HashMap<PathBuf, Listing>>,
}

impl FileCache {
    /// Lists a folder, reusing the last listing while the folder is unchanged.
    ///
    /// # Arguments
    /// * `folder` - An absolute folder.
    ///
    /// # Returns
    /// Up to ten thousand entries; empty when the folder cannot be read.
    pub fn list(&self, folder: &Path) -> Arc<Vec<FileEntry>> {
        let Ok(modified) = fs::metadata(folder).and_then(|metadata| metadata.modified()) else {
            return Arc::default();
        };
        let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(listing) = listings.get(folder)
            && listing.modified == modified
        {
            return Arc::clone(&listing.entries);
        }
        let entries = Arc::new(read_folder(folder));
        if listings.len() >= MAX_FOLDERS {
            listings.clear();
        }
        listings.insert(
            folder.to_path_buf(),
            Listing {
                modified,
                entries: Arc::clone(&entries),
            },
        );
        entries
    }
}

pub struct AppSources<'a> {
    pub commands: &'a Commands,
    pub files: &'a FileCache,
    pub outputs: &'a Outputs,
    pub cwd: &'a Path,
}

impl Sources for AppSources<'_> {
    fn commands(&self) -> &Commands {
        self.commands
    }

    fn spec(&self, key: &str) -> Option<Arc<Spec>> {
        SPECS.as_ref()?.get(key)
    }

    fn describe(&self, name: &str) -> Option<String> {
        SPECS.as_ref()?.describe(name).map(str::to_string)
    }

    fn files(&self, folder: &Path) -> Vec<FileEntry> {
        self.files.list(folder).as_ref().clone()
    }

    fn output(&self, script: &[String]) -> Option<Arc<str>> {
        self.outputs.get(self.cwd, script)
    }
}

/// Reads a folder's entries, following symbolic links to tell folders apart.
///
/// # Arguments
/// * `folder` - The folder.
///
/// # Returns
/// Names with whether each is a folder.
fn read_folder(folder: &Path) -> Vec<FileEntry> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .take(MAX_ENTRIES)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let folder = match entry.file_type() {
                Ok(kind) if kind.is_symlink() => entry.path().is_dir(),
                Ok(kind) => kind.is_dir(),
                Err(_) => false,
            };
            Some(FileEntry { name, folder })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustle_editor::complete::{Kind, Request, complete};

    #[test]
    fn the_embedded_pack_opens_and_describes_commands() {
        let specs = SPECS.as_ref().expect("the embedded pack opens");
        assert!(specs.describe("git").is_some());
        assert!(
            specs
                .get("git")
                .is_some_and(|spec| !spec.subcommands.is_empty())
        );
    }

    #[test]
    fn folders_are_listed_once_until_they_change() {
        let folder = std::env::temp_dir().join(format!("rustle-files-{}", std::process::id()));
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join("main.rs"), "x").unwrap();
        std::os::unix::fs::symlink(folder.join("src"), folder.join("link")).unwrap();
        let cache = FileCache::default();
        let first = cache.list(&folder);
        let mut names: Vec<(String, bool)> = first
            .iter()
            .map(|entry| (entry.name.clone(), entry.folder))
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                ("link".to_string(), true),
                ("main.rs".to_string(), false),
                ("src".to_string(), true),
            ]
        );
        assert!(Arc::ptr_eq(&first, &cache.list(&folder)));
        assert!(cache.list(&folder.join("missing")).is_empty());
        let commands = Commands::default();
        let outputs = Outputs::default();
        let sources = AppSources {
            commands: &commands,
            files: &cache,
            outputs: &outputs,
            cwd: &folder,
        };
        let request = Request {
            text: "cat ma",
            cursor: 6,
            cwd: &folder,
            home: &folder,
            comments: true,
        };
        let completion = complete(&request, &sources).unwrap();
        assert_eq!(completion.items[0].kind, Kind::File);
        assert_eq!(completion.items[0].insert, "main.rs ");
        fs::remove_dir_all(&folder).unwrap();
    }
}
