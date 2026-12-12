use std::path::{Path, PathBuf};

use crate::file::AliasFile;
use crate::model::{Alias, Problem};
use crate::rc::{
    BASH_LOGIN_FILES, BASH_RC, RcShell, RcState, RcTarget, bash_rc, rc_candidates, rc_state,
    with_rc_line, without_rc_line, zsh_rc,
};

pub const ALIAS_FILE: &str = ".config/rustle/aliases.sh";
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Creation {
    Private,
    Shared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsErrorKind {
    TooLarge,
    NotText,
    Denied,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsError {
    pub path: PathBuf,
    pub kind: FsErrorKind,
    pub message: String,
}

pub trait AliasFs {
    /// Reads a text file of at most `MAX_FILE_BYTES`.
    ///
    /// # Arguments
    /// * `path` - The file.
    ///
    /// # Returns
    /// The text, or `None` when the file does not exist.
    ///
    /// # Errors
    /// Returns why the file could not be read.
    fn read(&self, path: &Path) -> Result<Option<String>, FsError>;

    /// Replaces a file in one step, following a symlink to the real file and keeping its mode.
    ///
    /// # Arguments
    /// * `path` - The file.
    /// * `text` - The new contents.
    /// * `creation` - `Private` creates missing folders `0700` and the file `0600`; `Shared` creates only the file, `0644`.
    ///
    /// # Errors
    /// Returns why the file could not be written; nothing is changed then.
    fn write(&self, path: &Path, text: &str, creation: Creation) -> Result<(), FsError>;

    /// Follows symlinks.
    ///
    /// # Arguments
    /// * `path` - A path.
    ///
    /// # Returns
    /// The real path, or `path` itself when it does not resolve.
    fn resolve(&self, path: &Path) -> PathBuf;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    Invalid(Vec<Problem>),
    Fs(FsError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RcStatus {
    pub target: RcTarget,
    pub real: PathBuf,
    pub state: RcState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RcRemoval {
    Removed(PathBuf),
    KeptManual(PathBuf),
    Failed(FsError),
}

/// Places the alias file under a home folder.
///
/// # Arguments
/// * `home` - The home folder.
///
/// # Returns
/// `<home>/.config/rustle/aliases.sh`.
pub fn aliases_path(home: &Path) -> PathBuf {
    home.join(ALIAS_FILE)
}

/// Reads the alias file.
///
/// # Arguments
/// * `fs` - The file system.
/// * `home` - The home folder.
///
/// # Returns
/// The file, empty when it does not exist yet.
///
/// # Errors
/// Returns why it could not be read.
pub fn load(fs: &dyn AliasFs, home: &Path) -> Result<AliasFile, FsError> {
    let text = fs.read(&aliases_path(home))?;
    Ok(text.map(|text| AliasFile::parse(&text)).unwrap_or_default())
}

/// Reads the file as it is now, adds or replaces one alias and writes it back.
///
/// # Arguments
/// * `fs` - The file system.
/// * `home` - The home folder.
/// * `previous` - The name being edited, or `None` for a new alias.
/// * `alias` - The alias.
///
/// # Returns
/// The file as written.
///
/// # Errors
/// Returns the problems with the alias, or why the file could not be read or written.
pub fn save(
    fs: &dyn AliasFs,
    home: &Path,
    previous: Option<&str>,
    alias: Alias,
) -> Result<AliasFile, SaveError> {
    let mut file = load(fs, home).map_err(SaveError::Fs)?;
    file.upsert(previous, alias).map_err(SaveError::Invalid)?;
    fs.write(&aliases_path(home), &file.serialize(), Creation::Private)
        .map_err(SaveError::Fs)?;
    Ok(file)
}

/// Reads the file as it is now, removes one alias and writes it back.
///
/// # Arguments
/// * `fs` - The file system.
/// * `home` - The home folder.
/// * `name` - The alias name.
///
/// # Returns
/// The file as it is afterwards; it is not written when the alias was already gone.
///
/// # Errors
/// Returns why the file could not be read or written.
pub fn delete(fs: &dyn AliasFs, home: &Path, name: &str) -> Result<AliasFile, FsError> {
    let mut file = load(fs, home)?;
    if file.remove(name) {
        fs.write(&aliases_path(home), &file.serialize(), Creation::Private)?;
    }
    Ok(file)
}

/// Picks the startup files to offer: zsh's always, bash's when the user has bash files or a bash login shell.
///
/// # Arguments
/// * `fs` - The file system.
/// * `home` - The home folder.
/// * `zdotdir` - The user's `ZDOTDIR`, when set.
/// * `bash_login` - Whether the login shell is bash.
///
/// # Returns
/// The targets, zsh first.
pub fn rc_targets(
    fs: &dyn AliasFs,
    home: &Path,
    zdotdir: Option<&Path>,
    bash_login: bool,
) -> Vec<RcTarget> {
    let exists = |path: &Path| fs.read(path).ok().flatten();
    let mut targets = vec![RcTarget {
        shell: RcShell::Zsh,
        path: zsh_rc(home, zdotdir),
    }];
    let has_bash = [BASH_RC, BASH_LOGIN_FILES[0], BASH_LOGIN_FILES[1]]
        .iter()
        .any(|name| exists(&home.join(name)).is_some());
    if bash_login || has_bash {
        targets.push(RcTarget {
            shell: RcShell::Bash,
            path: bash_rc(home, &exists),
        });
    }
    targets
}

/// Reads how a startup file loads the alias file.
///
/// # Arguments
/// * `fs` - The file system.
/// * `target` - The startup file.
///
/// # Returns
/// Its state and its real path.
///
/// # Errors
/// Returns why it could not be read.
pub fn rc_status(fs: &dyn AliasFs, target: &RcTarget) -> Result<RcStatus, FsError> {
    let text = fs.read(&target.path)?;
    Ok(RcStatus {
        target: target.clone(),
        real: fs.resolve(&target.path),
        state: rc_state(text.as_deref()),
    })
}

/// Adds or removes Rustle's line in a startup file, reading it right before writing.
///
/// # Arguments
/// * `fs` - The file system.
/// * `path` - The startup file.
/// * `on` - True to add the line.
///
/// # Returns
/// The file's state afterwards.
///
/// # Errors
/// Returns why the file could not be read or written; it is left as it was.
pub fn set_rc(fs: &dyn AliasFs, path: &Path, on: bool) -> Result<RcState, FsError> {
    let text = fs.read(path)?;
    let current = text.as_deref().unwrap_or_default();
    let changed = if on {
        with_rc_line(current)
    } else {
        without_rc_line(current)
    };
    if changed != current {
        fs.write(path, &changed, Creation::Shared)?;
    }
    let exists = text.is_some() || changed != current;
    Ok(rc_state(exists.then_some(changed.as_str())))
}

/// Removes Rustle's line from every startup file that has it, for a full purge.
///
/// # Arguments
/// * `fs` - The file system.
/// * `home` - The home folder.
/// * `zdotdir` - The user's `ZDOTDIR`, when set.
///
/// # Returns
/// One entry per file that had the line, had a line of the user's own, or failed.
pub fn remove_rc_lines(fs: &dyn AliasFs, home: &Path, zdotdir: Option<&Path>) -> Vec<RcRemoval> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut report = Vec::new();
    for path in rc_candidates(home, zdotdir) {
        let real = fs.resolve(&path);
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        let text = match fs.read(&path) {
            Ok(Some(text)) => text,
            Ok(None) => continue,
            Err(error) => {
                report.push(RcRemoval::Failed(error));
                continue;
            }
        };
        match rc_state(Some(&text)) {
            RcState::Installed => {
                match fs.write(&path, &without_rc_line(&text), Creation::Shared) {
                    Ok(()) => report.push(RcRemoval::Removed(path)),
                    Err(error) => report.push(RcRemoval::Failed(error)),
                }
            }
            RcState::Manual => report.push(RcRemoval::KeptManual(path)),
            RcState::Missing | RcState::Absent => {}
        }
    }
    report
}

/// Tells whether saving an alias should offer the startup line: the first alias, and no file loads them yet.
///
/// # Arguments
/// * `before` - How many aliases the file had.
/// * `after` - How many it has now.
/// * `statuses` - The startup files' states.
///
/// # Returns
/// True to show the offer.
pub fn offer_rc(before: usize, after: usize, statuses: &[RcStatus]) -> bool {
    before == 0
        && after > 0
        && !statuses
            .iter()
            .any(|status| matches!(status.state, RcState::Installed | RcState::Manual))
}
