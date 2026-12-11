use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustle_core::shell::{NONCE_BYTES, encode_hex};
use rustle_pty::home_dir;
use rustle_shell::{INTEGRATION_FILES, ShellKind, parse_history};

const STATE_DIR: &str = "Library/Application Support/io.github.ikennmarcucci.Rustle";
const SHELL_DIR: &str = "shell";
const RUN_DIR: &str = "run";
const PRIVATE_DIR: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;
const HISTORY_TAIL: u64 = 4 * 1024 * 1024;

/// Returns the folder that holds Rustle's own files.
///
/// # Returns
/// `~/Library/Application Support/<bundle id>`.
pub fn state_root() -> PathBuf {
    state_root_in(&home_dir())
}

/// Returns the folder that holds Rustle's own files under a home folder.
///
/// # Arguments
/// * `home` - The home folder.
///
/// # Returns
/// `<home>/Library/Application Support/<bundle id>`.
pub fn state_root_in(home: &Path) -> PathBuf {
    home.join(STATE_DIR)
}

/// Writes the shell integration scripts under the state root, replacing only those that changed.
///
/// # Arguments
/// * `root` - The state root.
///
/// # Returns
/// The folder holding the scripts.
///
/// # Errors
/// Returns the I/O error when a folder or file cannot be written.
pub fn install_integration(root: &Path) -> io::Result<PathBuf> {
    let folder = root.join(SHELL_DIR);
    for file in INTEGRATION_FILES {
        let path = folder.join(file.path);
        if fs::read(&path).is_ok_and(|current| current == file.contents.as_bytes()) {
            continue;
        }
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("integration file has no folder"))?;
        fs::create_dir_all(parent)?;
        let mut temporary = path.clone().into_os_string();
        temporary.push(".tmp");
        fs::write(&temporary, file.contents)?;
        fs::rename(&temporary, &path)?;
    }
    Ok(folder)
}

/// Reads a fresh marker nonce from the system random source.
///
/// # Returns
/// 32 lowercase hex characters.
///
/// # Errors
/// Returns the I/O error when `/dev/urandom` cannot be read.
pub fn nonce() -> io::Result<String> {
    let mut bytes = [0u8; NONCE_BYTES];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(encode_hex(&bytes))
}

/// Saves a long submission where only the user can read it, for the shell to run and delete.
///
/// # Arguments
/// * `root` - The state root.
/// * `text` - The submitted text.
///
/// # Returns
/// The path of the new `0600` file inside the `0700` run folder.
///
/// # Errors
/// Returns the I/O error when the folder or the file cannot be written.
pub fn write_run_file(root: &Path, text: &str) -> io::Result<PathBuf> {
    let folder = root.join(RUN_DIR);
    DirBuilder::new()
        .recursive(true)
        .mode(PRIVATE_DIR)
        .create(&folder)?;
    fs::set_permissions(&folder, Permissions::from_mode(PRIVATE_DIR))?;
    let path = folder.join(nonce()?);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_FILE)
        .open(&path)?;
    file.write_all(text.as_bytes())?;
    Ok(path)
}

/// Reads the commands in the newest part of a shell's history file, never writing to it.
///
/// # Arguments
/// * `kind` - The shell that writes the file.
/// * `path` - The file named by the shell's `HISTFILE`.
///
/// # Returns
/// The commands, oldest first; empty when the file is missing, unreadable or not a regular file.
pub fn read_history(kind: ShellKind, path: &Path) -> Vec<String> {
    if !fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Vec::new();
    }
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let length = file.metadata().map_or(0, |metadata| metadata.len());
    let start = length.saturating_sub(HISTORY_TAIL);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err()
        || file.take(HISTORY_TAIL).read_to_end(&mut bytes).is_err()
    {
        return Vec::new();
    }
    let tail = if start > 0 {
        entry_boundary(&bytes)
    } else {
        &bytes[..]
    };
    parse_history(kind, tail)
}

/// Skips to the first entry that starts inside a cut-off history tail.
///
/// # Arguments
/// * `bytes` - The tail, which may start in the middle of an entry.
///
/// # Returns
/// The bytes after the first line break that does not continue a line.
fn entry_boundary(bytes: &[u8]) -> &[u8] {
    bytes
        .windows(2)
        .position(|pair| pair[1] == b'\n' && pair[0] != b'\\')
        .map_or(&[], |index| &bytes[index + 2..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integration_files_are_written_once_and_nonces_differ() {
        let root = std::env::temp_dir().join(format!("rustle-install-{}", std::process::id()));
        let folder = install_integration(&root).unwrap();
        for file in INTEGRATION_FILES {
            assert_eq!(
                fs::read_to_string(folder.join(file.path)).unwrap(),
                file.contents
            );
        }
        let zshenv = folder.join(INTEGRATION_FILES[0].path);
        let written = fs::metadata(&zshenv).unwrap().modified().unwrap();
        install_integration(&root).unwrap();
        assert_eq!(fs::metadata(&zshenv).unwrap().modified().unwrap(), written);
        let first = nonce().unwrap();
        assert_eq!(first.len(), NONCE_BYTES * 2);
        assert_ne!(first, nonce().unwrap());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn history_tails_start_on_an_entry_and_odd_files_read_empty() {
        let root = std::env::temp_dir().join(format!("rustle-history-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let small = root.join("small");
        fs::write(&small, ": 1:0;ls\nfor a\\\ndone\n").unwrap();
        assert_eq!(
            read_history(ShellKind::Zsh, &small),
            vec!["ls", "for a\ndone"]
        );
        assert_eq!(
            entry_boundary(b"art of one\\\nstill one\nnext\n"),
            b"next\n"
        );
        assert_eq!(entry_boundary(b"no break"), b"");
        let large = root.join("large");
        let line = "echo 0123456789\n";
        let count = usize::try_from(HISTORY_TAIL).unwrap() / line.len() + 10;
        fs::write(&large, format!("first\n{}last\n", line.repeat(count))).unwrap();
        let entries = read_history(ShellKind::Bash, &large);
        assert_eq!(entries.last().map(String::as_str), Some("last"));
        assert!(!entries.iter().any(|entry| entry == "first"));
        assert!(
            entries
                .iter()
                .all(|entry| entry == "echo 0123456789" || entry == "last")
        );
        assert!(read_history(ShellKind::Bash, &root).is_empty());
        assert!(read_history(ShellKind::Bash, &root.join("missing")).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_files_are_private_and_unique() {
        let root = std::env::temp_dir().join(format!("rustle-run-{}", std::process::id()));
        let first = write_run_file(&root, "echo 'a'\n").unwrap();
        let second = write_run_file(&root, "b").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&first).unwrap(), "echo 'a'\n");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&first), PRIVATE_FILE);
        assert_eq!(mode(first.parent().unwrap()), PRIVATE_DIR);
        fs::remove_dir_all(&root).unwrap();
    }
}
