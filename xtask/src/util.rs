use std::path::PathBuf;
use std::process::Command;

pub type XResult<T> = Result<T, String>;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Returns the absolute path of the workspace root.
///
/// # Returns
/// The parent directory of the xtask crate.
pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Creates a command for the cargo executable that launched xtask.
///
/// # Returns
/// A `Command` targeting `$CARGO`, or `cargo` when the variable is absent.
pub fn cargo() -> Command {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()))
}

/// Runs a command and fails when it exits unsuccessfully.
///
/// # Arguments
/// * `command` - The command to run with inherited standard streams.
///
/// # Errors
/// Returns an error when the command cannot start or exits with a non-zero status.
pub fn run(command: &mut Command) -> XResult<()> {
    let status = command
        .status()
        .map_err(|error| format!("cannot start {command:?}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?} failed with {status}"))
    }
}

/// Runs a command and captures its standard output as UTF-8 text.
///
/// # Arguments
/// * `command` - The command to run.
///
/// # Returns
/// The captured standard output.
///
/// # Errors
/// Returns an error when the command fails or its output is not valid UTF-8.
pub fn output(command: &mut Command) -> XResult<String> {
    let result = command
        .output()
        .map_err(|error| format!("cannot start {command:?}: {error}"))?;
    if !result.status.success() {
        return Err(format!(
            "{command:?} failed: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    String::from_utf8(result.stdout).map_err(|error| format!("invalid output: {error}"))
}

/// Converts an I/O error into an xtask error with context.
///
/// # Arguments
/// * `context` - Description of the operation that failed.
///
/// # Returns
/// A closure mapping `std::io::Error` to a descriptive message.
pub fn io_context(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> String {
    let context = context.into();
    move |error| format!("{context}: {error}")
}
