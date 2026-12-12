use std::path::{Path, PathBuf};

pub const RC_MARK: &str = "# rustle-aliases";
pub const RC_LINE: &str = "[ -f \"$HOME/.config/rustle/aliases.sh\" ] && . \"$HOME/.config/rustle/aliases.sh\" # rustle-aliases";
pub const ZSH_RC: &str = ".zshrc";
pub const BASH_RC: &str = ".bashrc";
pub const BASH_LOGIN_FILES: [&str; 3] = [".bash_profile", ".bash_login", ".profile"];

const ALIAS_FILE_HINT: &str = "rustle/aliases.sh";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RcShell {
    Zsh,
    Bash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RcTarget {
    pub shell: RcShell,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RcState {
    Missing,
    Absent,
    Installed,
    Manual,
}

/// Tells how a startup file loads the alias file.
///
/// # Arguments
/// * `text` - The file's text, or `None` when it does not exist.
///
/// # Returns
/// `Installed` for Rustle's marked line, `Manual` for a line of the user's own that sources the file.
pub fn rc_state(text: Option<&str>) -> RcState {
    let Some(text) = text else {
        return RcState::Missing;
    };
    let active: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    if active.iter().any(|line| line.contains(RC_MARK)) {
        RcState::Installed
    } else if active.iter().any(|line| line.contains(ALIAS_FILE_HINT)) {
        RcState::Manual
    } else {
        RcState::Absent
    }
}

/// Adds Rustle's line at the end of a startup file.
///
/// # Arguments
/// * `text` - The file's text, empty for a new file.
///
/// # Returns
/// The new text; unchanged when the line is already there.
pub fn with_rc_line(text: &str) -> String {
    if rc_state(Some(text)) == RcState::Installed {
        return text.to_string();
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(RC_LINE);
    out.push('\n');
    out
}

/// Removes Rustle's marked lines, leaving every other byte in place.
///
/// # Arguments
/// * `text` - The file's text.
///
/// # Returns
/// The text without the active lines that carry the mark.
pub fn without_rc_line(text: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| line.trim_start().starts_with('#') || !line.contains(RC_MARK))
        .collect()
}

/// Finds the zsh startup file read by interactive shells.
///
/// # Arguments
/// * `home` - The home folder.
/// * `zdotdir` - The user's `ZDOTDIR`, when set.
///
/// # Returns
/// `${ZDOTDIR:-$HOME}/.zshrc`.
pub fn zsh_rc(home: &Path, zdotdir: Option<&Path>) -> PathBuf {
    zdotdir.unwrap_or(home).join(ZSH_RC)
}

/// Finds the bash file a macOS terminal's login shell ends up reading.
///
/// # Arguments
/// * `home` - The home folder.
/// * `read` - Reads a file, `None` when it does not exist.
///
/// # Returns
/// `~/.bashrc` when the first login file loads it, else that login file, else `~/.bash_profile`.
pub fn bash_rc(home: &Path, read: &dyn Fn(&Path) -> Option<String>) -> PathBuf {
    for name in BASH_LOGIN_FILES {
        let path = home.join(name);
        if let Some(text) = read(&path) {
            return if text.contains(BASH_RC) {
                home.join(BASH_RC)
            } else {
                path
            };
        }
    }
    home.join(BASH_LOGIN_FILES[0])
}

/// Lists every startup file Rustle may have added its line to.
///
/// # Arguments
/// * `home` - The home folder.
/// * `zdotdir` - The user's `ZDOTDIR`, when set.
///
/// # Returns
/// The zsh files, `~/.bashrc` and the bash login files, without repeats.
pub fn rc_candidates(home: &Path, zdotdir: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = vec![zsh_rc(home, zdotdir), home.join(ZSH_RC), home.join(BASH_RC)];
    paths.extend(BASH_LOGIN_FILES.iter().map(|name| home.join(name)));
    let mut unique: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    unique
}
