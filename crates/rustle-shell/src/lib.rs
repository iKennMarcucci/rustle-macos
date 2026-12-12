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
/// * `request` - The shell, where the integration files live, the nonce and the inherited `ZDOTDIR`.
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
    let nonce = (NONCE_VARIABLE.to_string(), request.nonce.to_string());
    let mut env_remove = vec![USER_ZDOTDIR_VARIABLE.to_string()];
    match kind {
        ShellKind::Zsh => {
            let mut env = vec![
                (
                    ZDOTDIR_VARIABLE.to_string(),
                    path_text(&request.integration_dir.join(ZSH_DIR)),
                ),
                nonce,
            ];
            if let Some(zdotdir) = request.inherited_zdotdir {
                env.push((USER_ZDOTDIR_VARIABLE.to_string(), zdotdir.to_string()));
                env_remove.clear();
            }
            Launch {
                kind,
                argv0: format!("-{name}"),
                args: Vec::new(),
                env,
                env_remove,
            }
        }
        ShellKind::Bash => Launch {
            kind,
            argv0: name,
            args: vec![
                "--rcfile".to_string(),
                path_text(&request.integration_dir.join(BASH_RC)),
                "-i".to_string(),
            ],
            env: vec![nonce],
            env_remove,
        },
        ShellKind::Other => {
            env_remove.push(NONCE_VARIABLE.to_string());
            Launch {
                kind,
                argv0: format!("-{name}"),
                args: Vec::new(),
                env: Vec::new(),
                env_remove,
            }
        }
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
        }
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
            vec![
                ("ZDOTDIR".to_string(), "/state/shell/zsh".to_string()),
                ("RUSTLE_NONCE".to_string(), "abc123".to_string()),
            ]
        );
        assert_eq!(launch.env_remove, vec!["RUSTLE_USER_ZDOTDIR".to_string()]);
    }

    #[test]
    fn zsh_keeps_the_users_zdotdir_for_restore() {
        let launch = launch(request(Path::new("/bin/zsh"), Some("/Users/a/.config/zsh")));
        assert!(launch.env.contains(&(
            "RUSTLE_USER_ZDOTDIR".to_string(),
            "/Users/a/.config/zsh".to_string()
        )));
        assert!(launch.env_remove.is_empty());
    }

    #[test]
    fn bash_reads_the_rustle_rcfile_interactively() {
        let launch = launch(request(Path::new("/bin/bash"), None));
        assert_eq!(launch.argv0, "bash");
        assert_eq!(
            launch.args,
            vec!["--rcfile", "/state/shell/bash/rustle.bash", "-i"]
        );
        assert_eq!(
            launch.env,
            vec![("RUSTLE_NONCE".to_string(), "abc123".to_string())]
        );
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
        }
    }
}
