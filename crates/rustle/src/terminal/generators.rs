use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustle_editor::complete::{MAKE_TARGETS, SSH_HOSTS};
use rustle_pty::{Capture, capture};

const FRESH: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(1);
const MAX_OUTPUT: usize = 256 * 1024;
const MAX_ENTRIES: usize = 64;
const MAKEFILES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];
const SAFE_ENV: [(&str, &str); 7] = [
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
    ("GIT_CONFIG_VALUE_0", "false"),
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
];

type Key = (PathBuf, Vec<String>);

struct Entry {
    at: Instant,
    output: Arc<str>,
}

#[derive(Default)]
pub struct Outputs {
    entries: Mutex<HashMap<Key, Entry>>,
}

impl Outputs {
    /// Returns the last output of a generator in a folder, however old.
    ///
    /// # Arguments
    /// * `cwd` - The folder it ran in.
    /// * `script` - Its command line.
    ///
    /// # Returns
    /// The output, or `None` when it never ran there.
    pub fn get(&self, cwd: &Path, script: &[String]) -> Option<Arc<str>> {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .get(&(cwd.to_path_buf(), script.to_vec()))
            .map(|entry| Arc::clone(&entry.output))
    }

    /// Tells whether a generator should run again: it never ran in the folder or ran more than five seconds ago.
    ///
    /// # Arguments
    /// * `cwd` - The folder.
    /// * `script` - Its command line.
    ///
    /// # Returns
    /// True when the output is missing or old.
    pub fn stale(&self, cwd: &Path, script: &[String]) -> bool {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .get(&(cwd.to_path_buf(), script.to_vec()))
            .is_none_or(|entry| entry.at.elapsed() >= FRESH)
    }

    /// Keeps a generator's output.
    ///
    /// # Arguments
    /// * `cwd` - The folder it ran in.
    /// * `script` - Its command line.
    /// * `output` - What it printed; empty after a failure.
    ///
    /// # Returns
    /// True when the output differs from the one kept before.
    pub fn store(&self, cwd: &Path, script: &[String], output: Arc<str>) -> bool {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (cwd.to_path_buf(), script.to_vec());
        let changed = entries.get(&key).is_none_or(|entry| entry.output != output);
        if !entries.contains_key(&key) && entries.len() >= MAX_ENTRIES {
            entries.clear();
        }
        entries.insert(
            key,
            Entry {
                at: Instant::now(),
                output,
            },
        );
        changed
    }
}

/// Runs a generator in a folder, reading files directly for the generators Rustle provides itself.
///
/// # Arguments
/// * `script` - Its command line.
/// * `cwd` - The pane's folder.
/// * `home` - The user's home folder.
/// * `path` - The shell's `PATH`, when it reported one.
///
/// # Returns
/// The output; empty on failure, timeout or an unreadable file.
pub fn run(script: &[String], cwd: &Path, home: &Path, path: Option<&str>) -> Arc<str> {
    let output = match script {
        [name] if name == SSH_HOSTS => read_capped(&home.join(".ssh/config")),
        [name] if name == MAKE_TARGETS => MAKEFILES
            .iter()
            .find_map(|file| read_capped(&cwd.join(file))),
        _ => {
            let mut env: Vec<(String, String)> = SAFE_ENV
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            if let Some(path) = path.filter(|path| !path.is_empty()) {
                env.push(("PATH".to_string(), path.to_string()));
            }
            capture(&Capture {
                argv: script,
                cwd,
                env: &env,
                timeout: TIMEOUT,
                limit: MAX_OUTPUT,
            })
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        }
    };
    Arc::from(output.unwrap_or_default())
}

/// Reads the start of a text file.
///
/// # Arguments
/// * `path` - The file.
///
/// # Returns
/// Up to 256 KB of it, or `None` when it cannot be read.
fn read_capped(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(u64::try_from(MAX_OUTPUT).unwrap_or(u64::MAX))
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn outputs_are_fresh_for_five_seconds_and_report_changes() {
        let outputs = Outputs::default();
        let folder = Path::new("/tmp");
        let branches = script(&["git", "branch"]);
        assert!(outputs.stale(folder, &branches));
        assert!(outputs.get(folder, &branches).is_none());
        assert!(outputs.store(folder, &branches, Arc::from("main\n")));
        assert!(!outputs.stale(folder, &branches));
        assert!(!outputs.store(folder, &branches, Arc::from("main\n")));
        assert!(outputs.store(folder, &branches, Arc::from("main\ndev\n")));
        assert_eq!(
            outputs.get(folder, &branches).as_deref(),
            Some("main\ndev\n")
        );
        assert!(outputs.stale(Path::new("/"), &branches));
    }

    #[test]
    fn generators_run_in_the_folder_and_read_builtin_files() {
        let folder = std::env::temp_dir().join(format!("rustle-generators-{}", std::process::id()));
        fs_setup(&folder);
        let printed = run(
            &script(&[
                "/bin/sh",
                "-c",
                "pwd -P; echo $GIT_OPTIONAL_LOCKS; printenv PATH",
            ]),
            &folder,
            &folder,
            Some("/usr/bin:/bin"),
        );
        let lines: Vec<&str> = printed.lines().collect();
        assert!(lines[0].ends_with(&format!("rustle-generators-{}", std::process::id())));
        assert_eq!(&lines[1..], ["0", "/usr/bin:/bin"]);
        assert_eq!(
            &*run(&script(&[SSH_HOSTS]), &folder, &folder, None),
            "Host web\n"
        );
        assert_eq!(
            &*run(&script(&[MAKE_TARGETS]), &folder, &folder, None),
            "build:\n"
        );
        assert_eq!(
            &*run(
                &script(&["/bin/sh", "-c", "exit 1"]),
                &folder,
                &folder,
                None
            ),
            ""
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    fn fs_setup(folder: &Path) {
        std::fs::create_dir_all(folder.join(".ssh")).unwrap();
        std::fs::write(folder.join(".ssh/config"), "Host web\n").unwrap();
        std::fs::write(folder.join("Makefile"), "build:\n").unwrap();
    }
}
