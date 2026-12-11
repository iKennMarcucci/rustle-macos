mod bundle;
mod deps;
mod fig;
mod size;
mod util;

use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <bundle | dmg | size-report [--gate] | check-deps | fig-import <package dir>>";

/// Dispatches the xtask subcommand given on the command line.
///
/// # Returns
/// `ExitCode::SUCCESS` when the subcommand completes, `ExitCode::FAILURE` otherwise.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("bundle") => bundle::bundle().map(|_| ()),
        Some("dmg") => bundle::dmg().map(|_| ()),
        Some("size-report") => size::report(args.iter().any(|arg| arg == "--gate")),
        Some("check-deps") => deps::check(),
        Some("fig-import") => match args.get(1) {
            Some(package) => fig::import(std::path::Path::new(package)),
            None => Err(USAGE.to_string()),
        },
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
