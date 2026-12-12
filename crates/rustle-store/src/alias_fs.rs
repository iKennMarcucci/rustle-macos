use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustle_alias::{AliasFs, Creation, FsError, FsErrorKind, MAX_FILE_BYTES};

const MAX_LINKS: usize = 40;
const PRIVATE_FOLDER: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;
const SHARED_FILE: u32 = 0o644;
const MODE_BITS: u32 = 0o7777;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, Default)]
pub struct FileAliasFs;

impl AliasFs for FileAliasFs {
    fn read(&self, path: &Path) -> Result<Option<String>, FsError> {
        let real = self.resolve(path);
        let file = match File::open(&real) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(fs_error(&real, &error)),
        };
        let metadata = file.metadata().map_err(|error| fs_error(&real, &error))?;
        if !metadata.is_file() {
            return Err(FsError {
                path: real,
                kind: FsErrorKind::Other,
                message: "not a regular file".to_string(),
            });
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| fs_error(&real, &error))?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(FsError {
                path: real,
                kind: FsErrorKind::TooLarge,
                message: format!("larger than {MAX_FILE_BYTES} bytes"),
            });
        }
        String::from_utf8(bytes).map(Some).map_err(|_| FsError {
            path: real,
            kind: FsErrorKind::NotText,
            message: "not UTF-8 text".to_string(),
        })
    }

    fn write(&self, path: &Path, text: &str, creation: Creation) -> Result<(), FsError> {
        let real = self.resolve(path);
        write_atomic(&real, text, creation).map_err(|error| fs_error(&real, &error))
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        let mut current = path.to_path_buf();
        for _ in 0..MAX_LINKS {
            let Ok(target) = fs::read_link(&current) else {
                return current;
            };
            current = match current.parent() {
                Some(parent) if target.is_relative() => parent.join(target),
                _ => target,
            };
        }
        current
    }
}

/// Replaces a file through a temporary sibling, keeping the mode of the file it replaces.
///
/// # Arguments
/// * `path` - The real file, symlinks already followed.
/// * `text` - The new contents.
/// * `creation` - The modes for a file or folder that does not exist yet.
///
/// # Errors
/// Any I/O error; the temporary file is removed and the original stays as it was.
fn write_atomic(path: &Path, text: &str, creation: Creation) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent folder"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    if !parent.is_dir() {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        if creation == Creation::Private {
            builder.mode(PRIVATE_FOLDER);
        }
        builder.create(parent)?;
    }
    let mode = match fs::metadata(path) {
        Ok(metadata) => metadata.permissions().mode() & MODE_BITS,
        Err(error) if error.kind() == io::ErrorKind::NotFound => match creation {
            Creation::Private => PRIVATE_FILE,
            Creation::Shared => SHARED_FILE,
        },
        Err(error) => return Err(error),
    };
    let temp = parent.join(format!(
        ".{}.rustle-{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = fill_and_swap(&temp, path, text, mode);
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Writes the temporary file, gives it its final mode and renames it over the target.
///
/// # Arguments
/// * `temp` - The temporary file, which must not exist.
/// * `path` - The file to replace.
/// * `text` - The contents.
/// * `mode` - The permission bits.
///
/// # Errors
/// Any I/O error.
fn fill_and_swap(temp: &Path, path: &Path, text: &str, mode: u32) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_FILE)
        .open(temp)?;
    file.write_all(text.as_bytes())?;
    file.set_permissions(Permissions::from_mode(mode))?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}

/// Turns an I/O error into the port's error.
///
/// # Arguments
/// * `path` - The file involved.
/// * `error` - The error.
///
/// # Returns
/// `Denied` for permission and read-only errors, else `Other`.
fn fs_error(path: &Path, error: &io::Error) -> FsError {
    let kind = match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => FsErrorKind::Denied,
        _ => FsErrorKind::Other,
    };
    FsError {
        path: path.to_path_buf(),
        kind,
        message: error.to_string(),
    }
}
