#![forbid(unsafe_code)]

mod commands;
mod history;
mod metadata;
mod submission;
mod syntax;

use std::path::Path;

use rustle_core::shell::NONCE_VARIABLE;

pub use commands::{CommandIndex, PathScanner};
pub use history::parse_history;
pub use metadata::ShellMetadata;
pub use submission::{BASH_KEYS_LIMIT, Delivery, deliver, run_file, sanitize};
pub use syntax::{Analysis, CommandWord, Dialect, RESERVED_WORDS, Span, SpanKind, analyze};

pub const USER_ZDOTDIR_VARIABLE: &str = "RUSTLE_USER_ZDOTDIR";
pub const ALIASES_VARIABLE: &str = "RUSTLE_ALIASES";
const ZDOTDIR_VARIABLE: &str = "ZDOTDIR";
const ZSH_DIR: &str = "zsh";
const BASH_RC: &str = "bash/rustle.bash";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntegrationFile {
    pub path: &'static str,
    pub contents: &'static str,
}

pub const INTEGRATION_FILES: [IntegrationFile; 2] = [
    IntegrationFile {
        path: "zsh/.zshenv",
        contents: include_str!("../scripts/zshenv.zsh"),
    },
    IntegrationFile {
        path: BASH_RC,
        contents: include_str!("../scripts/rustle.bash"),
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Zsh,
    Bash,
    Other,
}

impl ShellKind {
    /// Recognizes the shell family from its program path.
    ///
    /// # Arguments
    /// * `program` - Path of the shell binary.
    ///
    /// # Returns
    /// Zsh or bash when the file name says so, else `Other`.
    pub fn detect(program: &Path) -> Self {
        match program.file_name().and_then(|name| name.to_str()) {
            Some("zsh") => Self::Zsh,
            Some("bash") => Self::Bash,
            _ => Self::Other,
        }
    }

    /// Tells whether Rustle ships an integration for this shell.
    ///
    /// # Returns
    /// True for zsh and bash.
    pub fn integrated(self) -> bool {
        self != Self::Other
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LaunchRequest<'a> {
    pub program: &'a Path,
    pub integration_dir: &'a Path,
    pub nonce: &'a str,
    pub inherited_zdotdir: Option<&'a str>,
    pub aliases: Option<&'a Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub kind: ShellKind,
    pub argv0: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

/// Builds the argv and environment that start a shell with Rustle's integration.
///
/// # Arguments
/// * `request` - The shell, the integration folder, the nonce, the inherited `ZDOTDIR` and the alias file.
///
/// # Returns
/// The launch for zsh or bash, or a plain login shell for other shells.
pub fn launch(request: LaunchRequest<'_>) -> Launch {
    let kind = ShellKind::detect(request.program);
    let name = request
        .program
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sh".to_string());
    let mut env = Vec::new();
    let (argv0, args) = match kind {
        ShellKind::Zsh => {
            env.push((
                ZDOTDIR_VARIABLE.to_string(),
                path_text(&request.integration_dir.join(ZSH_DIR)),
            ));
            if let Some(zdotdir) = request.inherited_zdotdir {
                env.push((USER_ZDOTDIR_VARIABLE.to_string(), zdotdir.to_string()));
            }
            (format!("-{name}"), Vec::new())
        }
        ShellKind::Bash => (
            name,
            vec![
                "--rcfile".to_string(),
                path_text(&request.integration_dir.join(BASH_RC)),
                "-i".to_string(),
            ],
        ),
        ShellKind::Other => (format!("-{name}"), Vec::new()),
    };
    if kind.integrated() {
        env.push((NONCE_VARIABLE.to_string(), request.nonce.to_string()));
        if let Some(aliases) = request.aliases {
            env.push((ALIASES_VARIABLE.to_string(), path_text(aliases)));
        }
    }
    let env_remove = [USER_ZDOTDIR_VARIABLE, ALIASES_VARIABLE, NONCE_VARIABLE]
        .into_iter()
        .filter(|key| !env.iter().any(|(name, _)| name == key))
        .map(str::to_string)
        .collect();
    Launch {
        kind,
        argv0,
        args,
        env,
        env_remove,
    }
}

/// Converts a path to the text a shell receives.
///
/// # Arguments
/// * `path` - The path.
///
/// # Returns
/// The path as UTF-8, with invalid bytes replaced.
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(program: &'a Path, zdotdir: Option<&'a str>) -> LaunchRequest<'a> {
        LaunchRequest {
            program,
            integration_dir: Path::new("/state/shell"),
            nonce: "abc123",
            inherited_zdotdir: zdotdir,
            aliases: None,
        }
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn detects_shell_family() {
        assert_eq!(ShellKind::detect(Path::new("/bin/zsh")), ShellKind::Zsh);
        assert_eq!(
            ShellKind::detect(Path::new("/opt/homebrew/bin/bash")),
            ShellKind::Bash
        );
        assert_eq!(
            ShellKind::detect(Path::new("/usr/local/bin/fish")),
            ShellKind::Other
        );
        assert!(!ShellKind::Other.integrated());
    }

    #[test]
    fn zsh_runs_as_login_shell_through_rustle_zdotdir() {
        let launch = launch(request(Path::new("/bin/zsh"), None));
        assert_eq!(launch.argv0, "-zsh");
        assert!(launch.args.is_empty());
        assert_eq!(
            launch.env,
            pairs(&[("ZDOTDIR", "/state/shell/zsh"), ("RUSTLE_NONCE", "abc123")])
        );
        assert_eq!(
            launch.env_remove,
            vec!["RUSTLE_USER_ZDOTDIR", "RUSTLE_ALIASES"]
        );
    }

    #[test]
    fn zsh_keeps_the_users_zdotdir_for_restore() {
        let launch = launch(request(Path::new("/bin/zsh"), Some("/Users/a/.config/zsh")));
        assert!(launch.env.contains(&(
            "RUSTLE_USER_ZDOTDIR".to_string(),
            "/Users/a/.config/zsh".to_string()
        )));
        assert_eq!(launch.env_remove, vec!["RUSTLE_ALIASES"]);
    }

    #[test]
    fn integrated_shells_get_the_alias_file_and_others_lose_every_rustle_variable() {
        let file = Path::new("/home/a/.config/rustle/aliases.sh");
        for (program, first) in [("/bin/zsh", "ZDOTDIR"), ("/bin/bash", "RUSTLE_NONCE")] {
            let mut request = request(Path::new(program), None);
            request.aliases = Some(file);
            let launch = launch(request);
            assert_eq!(launch.env[0].0, first);
            assert_eq!(
                launch.env.last(),
                Some(&(
                    "RUSTLE_ALIASES".to_string(),
                    file.to_string_lossy().into_owned()
                ))
            );
            assert_eq!(launch.env_remove, vec!["RUSTLE_USER_ZDOTDIR"]);
        }
        let mut request = request(Path::new("/usr/local/bin/fish"), Some("/z"));
        request.aliases = Some(file);
        let launch = launch(request);
        assert!(launch.env.is_empty());
        assert_eq!(
            launch.env_remove,
            vec!["RUSTLE_USER_ZDOTDIR", "RUSTLE_ALIASES", "RUSTLE_NONCE"]
        );
    }

    #[test]
    fn bash_reads_the_rustle_rcfile_interactively() {
        let launch = launch(request(Path::new("/bin/bash"), None));
        assert_eq!(launch.argv0, "bash");
        assert_eq!(
            launch.args,
            vec!["--rcfile", "/state/shell/bash/rustle.bash", "-i"]
        );
        assert_eq!(launch.env, pairs(&[("RUSTLE_NONCE", "abc123")]));
    }

    #[test]
    fn other_shells_start_plain_without_a_nonce() {
        let launch = launch(request(Path::new("/opt/homebrew/bin/fish"), None));
        assert_eq!(launch.kind, ShellKind::Other);
        assert_eq!(launch.argv0, "-fish");
        assert!(launch.env.is_empty());
        assert!(launch.env_remove.contains(&"RUSTLE_NONCE".to_string()));
    }

    #[test]
    fn scripts_print_the_shared_marker_code() {
        for file in INTEGRATION_FILES {
            assert!(file.contents.contains(rustle_core::shell::MARKER_CODE));
            assert!(file.contents.contains(NONCE_VARIABLE));
            assert!(file.contents.contains(ALIASES_VARIABLE));
        }
    }
}
