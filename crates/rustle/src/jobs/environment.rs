use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rustle_alias::single_quoted;
use rustle_pty::{Capture, capture, home_dir, user_shell};

use crate::terminal::{LOCALE_VARIABLES, REMOVED_ENV, default_locale};

pub const PRINT_ENV_FLAG: &str = "--print-env";
const BEGIN: &[u8] = b"\x1eRUSTLE-ENV-BEGIN\x1e\n";
const END: &[u8] = b"\x1eRUSTLE-ENV-END\x1e\n";
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTURE_LIMIT: usize = 4 * 1024 * 1024;
const CACHE_AGE: Duration = Duration::from_secs(600);
const FALLBACK_SHELL: &str = "/bin/zsh";
const CAPTURE_SHELLS: [&str; 3] = ["zsh", "bash", "fish"];
const STEP_SHELLS: [&str; 2] = ["zsh", "bash"];
const RC_FILES: [&str; 8] = [
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".zlogin",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".bashrc",
];
const DROPPED: [&str; 4] = ["SHLVL", "PWD", "OLDPWD", "_"];
const RESERVED_PREFIX: &str = "RUSTLE_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvSource {
    pub shell: PathBuf,
    pub exe: PathBuf,
    pub home: PathBuf,
    pub zdotdir: Option<PathBuf>,
    pub extra: Vec<(String, String)>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginEnv {
    pub vars: Vec<(String, String)>,
    pub captured: bool,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    at: Instant,
    stamps: Vec<Option<SystemTime>>,
    env: LoginEnv,
}

#[derive(Debug, Clone, Default)]
pub struct EnvCache {
    entry: Option<CacheEntry>,
}

/// Prints this process's environment between markers, each `NAME=value` ending in NUL.
///
/// # Returns
/// The exit status: 0 when everything was written.
pub fn print_env() -> i32 {
    let mut out = BEGIN.to_vec();
    for (name, value) in std::env::vars_os() {
        out.extend_from_slice(name.as_bytes());
        out.push(b'=');
        out.extend_from_slice(value.as_bytes());
        out.push(0);
    }
    out.extend_from_slice(END);
    let mut stdout = io::stdout().lock();
    match stdout.write_all(&out).and_then(|()| stdout.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// Finds the first occurrence of a byte string.
///
/// # Arguments
/// * `haystack` - The bytes to search.
/// * `needle` - The bytes to find.
///
/// # Returns
/// The offset of the match.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Reads the environment `--print-env` wrote, ignoring anything the startup files printed around it.
///
/// # Arguments
/// * `output` - Everything the shell wrote to stdout.
///
/// # Returns
/// The variables in order, or `None` when the markers are missing.
pub fn parse_env(output: &[u8]) -> Option<Vec<(String, String)>> {
    let start = find(output, BEGIN)? + BEGIN.len();
    let body = &output[start..];
    let end = find(body, END)?;
    Some(
        body[..end]
            .split(|byte| *byte == 0)
            .filter_map(|entry| {
                let (name, value) = std::str::from_utf8(entry).ok()?.split_once('=')?;
                (!name.is_empty()).then(|| (name.to_string(), value.to_string()))
            })
            .collect(),
    )
}

/// Picks a shell by its file name, falling back to zsh.
///
/// # Arguments
/// * `shell` - The candidate.
/// * `allowed` - Accepted file names.
///
/// # Returns
/// The candidate when allowed, else `/bin/zsh`.
fn shell_among(shell: PathBuf, allowed: &[&str]) -> PathBuf {
    let accepted = shell
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| allowed.contains(&name));
    if accepted {
        shell
    } else {
        PathBuf::from(FALLBACK_SHELL)
    }
}

/// Returns the shell that runs job steps: the user's when it is zsh or bash.
///
/// # Returns
/// The shell path.
pub fn step_shell() -> PathBuf {
    shell_among(user_shell(), &STEP_SHELLS)
}

impl EnvSource {
    /// Describes the capture for the user running Rustle.
    ///
    /// # Returns
    /// The user's shell, this binary, the home folder and `ZDOTDIR`.
    pub fn current() -> Self {
        Self {
            shell: shell_among(user_shell(), &CAPTURE_SHELLS),
            exe: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("rustle")),
            home: home_dir(),
            zdotdir: std::env::var_os("ZDOTDIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            extra: vec![("TERM".to_string(), "xterm-256color".to_string())],
            timeout: CAPTURE_TIMEOUT,
        }
    }

    /// Reads the modification time of every startup file that shapes the login environment.
    ///
    /// # Returns
    /// One entry per candidate file, `None` when it does not exist.
    fn stamps(&self) -> Vec<Option<SystemTime>> {
        let folders: Vec<&Path> = std::iter::once(self.home.as_path())
            .chain(self.zdotdir.as_deref())
            .collect();
        folders
            .iter()
            .flat_map(|folder| RC_FILES.iter().map(move |name| folder.join(name)))
            .map(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
            .collect()
    }

    /// Runs an interactive login shell that prints its environment.
    ///
    /// # Returns
    /// The variables, or `None` when the shell failed, timed out or printed no markers.
    pub fn capture(&self) -> Option<Vec<(String, String)>> {
        let command = format!(
            "{} {PRINT_ENV_FLAG}",
            single_quoted(&self.exe.to_string_lossy())
        );
        let argv = [
            self.shell.to_string_lossy().into_owned(),
            "-l".to_string(),
            "-i".to_string(),
            "-c".to_string(),
            command,
        ];
        let output = capture(&Capture {
            argv: &argv,
            cwd: &self.home,
            env: &self.extra,
            timeout: self.timeout,
            limit: CAPTURE_LIMIT,
        })?;
        parse_env(&output)
    }
}

impl EnvCache {
    /// Returns the login environment, capturing it again when it is old or a startup file changed.
    ///
    /// # Arguments
    /// * `source` - How to capture it.
    /// * `now` - The current instant.
    ///
    /// # Returns
    /// The captured environment, or this process's own when the capture failed.
    pub fn get(&mut self, source: &EnvSource, now: Instant) -> LoginEnv {
        let stamps = source.stamps();
        if let Some(entry) = &self.entry
            && now.saturating_duration_since(entry.at) < CACHE_AGE
            && entry.stamps == stamps
        {
            return entry.env.clone();
        }
        let env = match source.capture() {
            Some(vars) => LoginEnv {
                vars,
                captured: true,
            },
            None => LoginEnv {
                vars: std::env::vars().collect(),
                captured: false,
            },
        };
        self.entry = Some(CacheEntry {
            at: now,
            stamps,
            env: env.clone(),
        });
        env
    }
}

/// Sets a variable, replacing an earlier value in place.
///
/// # Arguments
/// * `env` - The environment.
/// * `name` - The variable.
/// * `value` - Its value.
fn set(env: &mut Vec<(String, String)>, name: &str, value: &str) {
    match env.iter_mut().find(|(key, _)| key == name) {
        Some(entry) => entry.1 = value.to_string(),
        None => env.push((name.to_string(), value.to_string())),
    }
}

/// Builds the environment every step of a run starts from.
///
/// # Arguments
/// * `login` - The captured login environment.
/// * `job` - The job's name, exported as `RUSTLE_JOB`.
/// * `cwd` - The step folder, exported as `PWD`.
/// * `extra` - The job's own variables, then the secrets.
///
/// # Returns
/// The login environment without Rustle's and the parent terminal's variables, plus the terminal identity and `extra`.
pub fn job_env(
    login: &LoginEnv,
    job: &str,
    cwd: &Path,
    extra: &[(String, String)],
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = login
        .vars
        .iter()
        .filter(|(name, _)| {
            !name.starts_with(RESERVED_PREFIX)
                && !DROPPED.contains(&name.as_str())
                && !REMOVED_ENV.contains(&name.as_str())
        })
        .cloned()
        .collect();
    set(&mut env, "TERM", "xterm-256color");
    set(&mut env, "COLORTERM", "truecolor");
    set(&mut env, "TERM_PROGRAM", "Rustle");
    set(&mut env, "TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
    let has_locale = LOCALE_VARIABLES.iter().any(|locale| {
        env.iter()
            .any(|(name, value)| name == locale && !value.is_empty())
    });
    if !has_locale {
        set(&mut env, "LANG", &default_locale());
    }
    set(&mut env, "PWD", &cwd.to_string_lossy());
    set(&mut env, "RUSTLE_JOB", job);
    for (name, value) in extra {
        set(&mut env, name, value);
    }
    env
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Home(PathBuf);

    impl Home {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "rustle-env-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn script(&self, name: &str, body: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        fn source(&self, shell: &str) -> EnvSource {
            let printer = self.script(
                "print env",
                "printf '\\036RUSTLE-ENV-BEGIN\\036\\n'; /usr/bin/env -0; printf '\\036RUSTLE-ENV-END\\036\\n'",
            );
            EnvSource {
                shell: PathBuf::from(shell),
                exe: printer,
                home: self.0.clone(),
                zdotdir: None,
                extra: vec![
                    ("HOME".to_string(), self.0.to_string_lossy().into_owned()),
                    ("ZDOTDIR".to_string(), self.0.to_string_lossy().into_owned()),
                    ("BASH_ENV".to_string(), String::new()),
                ],
                timeout: Duration::from_secs(10),
            }
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn value<'a>(vars: &'a [(String, String)], name: &str) -> Option<&'a str> {
        vars.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn parsing_ignores_chatter_and_keeps_equals_and_newlines_in_values() {
        let mut output = b"Welcome back!\n\x1b[1mbanner\x1b[0m\n".to_vec();
        output.extend_from_slice(BEGIN);
        output.extend_from_slice(b"A=1\0B=x=y\0MULTI=one\ntwo\0=nameless\0BAD\xff=1\0");
        output.extend_from_slice(END);
        output.extend_from_slice(b"logout chatter\n");
        assert_eq!(
            parse_env(&output),
            Some(vec![
                ("A".to_string(), "1".to_string()),
                ("B".to_string(), "x=y".to_string()),
                ("MULTI".to_string(), "one\ntwo".to_string()),
            ])
        );
        assert_eq!(parse_env(b"no markers"), None);
        let mut cut = BEGIN.to_vec();
        cut.extend_from_slice(b"A=1\0");
        assert_eq!(parse_env(&cut), None);
    }

    #[test]
    fn the_capture_reads_interactive_startup_files_of_zsh_and_bash() {
        let home = Home::new();
        fs::write(
            home.0.join(".zshrc"),
            "echo zsh says hi\nexport FROM_RC=zsh\nexport PATH=\"/opt/rc-bin:$PATH\"\n",
        )
        .unwrap();
        fs::write(
            home.0.join(".bash_profile"),
            "[ -f ~/.bashrc ] && . ~/.bashrc\n",
        )
        .unwrap();
        fs::write(
            home.0.join(".bashrc"),
            "echo bash says hi\nexport FROM_RC=bash\n",
        )
        .unwrap();
        let zsh = home.source("/bin/zsh").capture().unwrap();
        assert_eq!(value(&zsh, "FROM_RC"), Some("zsh"));
        assert!(value(&zsh, "PATH").unwrap().starts_with("/opt/rc-bin:"));
        let bash = home.source("/bin/bash").capture().unwrap();
        assert_eq!(value(&bash, "FROM_RC"), Some("bash"));
    }

    #[test]
    fn a_failing_or_slow_shell_gives_no_capture() {
        let home = Home::new();
        let mut source = home.source("/bin/zsh");
        source.shell = home.script("broken", "exit 3");
        assert_eq!(source.capture(), None);
        source.shell = home.script("silent", "echo no markers");
        assert_eq!(source.capture(), None);
        source.shell = home.script("slow", "sleep 30");
        source.timeout = Duration::from_millis(300);
        let started = Instant::now();
        assert_eq!(source.capture(), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_cache_captures_again_when_old_or_a_startup_file_changes() {
        let home = Home::new();
        let counter = home.0.join("count");
        let mut source = home.source("/bin/zsh");
        source.shell = home.script(
            "counting",
            &format!(
                "echo x >> '{}'; exec /bin/zsh \"$@\"",
                counter.to_string_lossy()
            ),
        );
        let captures = || {
            fs::read_to_string(&counter)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let mut cache = EnvCache::default();
        let start = Instant::now();
        assert!(cache.get(&source, start).captured);
        assert!(cache.get(&source, start + Duration::from_secs(60)).captured);
        assert_eq!(captures(), 1);
        fs::write(home.0.join(".zshrc"), "export CHANGED=1\n").unwrap();
        let env = cache.get(&source, start + Duration::from_secs(61));
        assert_eq!(value(&env.vars, "CHANGED"), Some("1"));
        assert_eq!(captures(), 2);
        cache.get(&source, start + Duration::from_secs(61) + CACHE_AGE);
        assert_eq!(captures(), 3);
        source.shell = home.script("broken", "exit 1");
        let fallback = cache.get(&source, start + Duration::from_secs(9999));
        assert!(!fallback.captured);
        assert_eq!(fallback.vars, std::env::vars().collect::<Vec<_>>());
    }

    #[test]
    fn step_environments_drop_rustle_and_terminal_leftovers() {
        let login = LoginEnv {
            vars: [
                ("PATH", "/usr/bin"),
                ("HOME", "/Users/test"),
                ("RUSTLE_NO_ACTIVATE", "1"),
                ("RUSTLE_JOB_COMMAND", "rm"),
                ("SHLVL", "3"),
                ("PWD", "/old"),
                ("OLDPWD", "/older"),
                ("_", "/usr/bin/env"),
                ("TERM", "dumb"),
                ("TMUX", "/tmp/tmux"),
                ("COLUMNS", "80"),
                ("LANG", "es_ES.UTF-8"),
            ]
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
            captured: true,
        };
        let extra = vec![
            ("RUST_LOG".to_string(), "debug".to_string()),
            ("PATH".to_string(), "/job/bin".to_string()),
            ("RUSTLE_SECRET_token".to_string(), "s3cret".to_string()),
        ];
        let env = job_env(&login, "Deploy", Path::new("/srv/app"), &extra);
        let names: Vec<&str> = env.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "PATH",
                "HOME",
                "TERM",
                "LANG",
                "COLORTERM",
                "TERM_PROGRAM",
                "TERM_PROGRAM_VERSION",
                "PWD",
                "RUSTLE_JOB",
                "RUST_LOG",
                "RUSTLE_SECRET_token",
            ]
        );
        assert_eq!(value(&env, "PATH"), Some("/job/bin"));
        assert_eq!(value(&env, "TERM"), Some("xterm-256color"));
        assert_eq!(value(&env, "LANG"), Some("es_ES.UTF-8"));
        assert_eq!(value(&env, "PWD"), Some("/srv/app"));
        assert_eq!(value(&env, "RUSTLE_JOB"), Some("Deploy"));
        let bare = job_env(
            &LoginEnv {
                vars: Vec::new(),
                captured: false,
            },
            "x",
            Path::new("/"),
            &[],
        );
        assert!(value(&bare, "LANG").is_some_and(|lang| lang.ends_with("UTF-8")));
    }

    #[test]
    fn step_shells_are_zsh_or_bash() {
        assert_eq!(
            shell_among(PathBuf::from("/opt/homebrew/bin/bash"), &STEP_SHELLS),
            PathBuf::from("/opt/homebrew/bin/bash")
        );
        assert_eq!(
            shell_among(PathBuf::from("/opt/homebrew/bin/fish"), &STEP_SHELLS),
            PathBuf::from(FALLBACK_SHELL)
        );
        assert_eq!(
            shell_among(PathBuf::from("/opt/homebrew/bin/fish"), &CAPTURE_SHELLS),
            PathBuf::from("/opt/homebrew/bin/fish")
        );
    }
}
