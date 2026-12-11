use std::fs;
use std::io::Write;
use std::path::Path;

use crate::bundle::{APP_NAME, dmg_name};
use crate::fig::SPECS_PATH;
use crate::util::{XResult, io_context, workspace_root};

const MAX_APP_BYTES: u64 = 14_000_000;
const MAX_DMG_BYTES: u64 = 10_000_000;
const MAX_SPECS_BYTES: u64 = 3_000_000;

/// Prints the size of the binary, bundle and disk image, optionally enforcing the limits.
///
/// # Arguments
/// * `gate` - When true, fails if a limit is exceeded or the disk image is missing.
///
/// # Errors
/// Returns an error when the bundle is missing or a gated limit is exceeded.
pub fn report(gate: bool) -> XResult<()> {
    let root = workspace_root();
    let dist = root.join("dist");
    let app = dist.join(APP_NAME);
    let binary_bytes = fs::metadata(app.join("Contents/MacOS/rustle"))
        .map_err(io_context(
            "bundle not found, run `cargo xtask bundle` first",
        ))?
        .len();
    let app_bytes = dir_size(&app)?;
    let dmg_bytes = fs::metadata(dist.join(dmg_name()))
        .ok()
        .map(|meta| meta.len());
    let specs_bytes = fs::metadata(root.join(SPECS_PATH))
        .ok()
        .map(|meta| meta.len());
    let rows = [
        ("binary", Some(binary_bytes), None),
        ("Rustle.app", Some(app_bytes), Some(MAX_APP_BYTES)),
        ("dmg", dmg_bytes, Some(MAX_DMG_BYTES)),
        ("spec pack", specs_bytes, Some(MAX_SPECS_BYTES)),
    ];
    let table = render_table(&rows);
    println!("{table}");
    write_step_summary(&table)?;
    if !gate {
        return Ok(());
    }
    let dmg_bytes = dmg_bytes.ok_or("disk image missing, run `cargo xtask dmg` first")?;
    let specs_bytes = specs_bytes.ok_or("spec pack missing, run `cargo xtask fig-import` first")?;
    if app_bytes > MAX_APP_BYTES || dmg_bytes > MAX_DMG_BYTES || specs_bytes > MAX_SPECS_BYTES {
        return Err("size gate exceeded".to_string());
    }
    println!("size gate: ok");
    Ok(())
}

/// Renders the size rows as a Markdown table.
///
/// # Arguments
/// * `rows` - Artifact name, measured size and optional limit, in bytes.
///
/// # Returns
/// A Markdown table with sizes in megabytes.
fn render_table(rows: &[(&str, Option<u64>, Option<u64>)]) -> String {
    let mut table = String::from("| Artifact | Size (MB) | Limit (MB) |\n|---|---|---|\n");
    for (name, bytes, limit) in rows {
        let size = bytes.map_or("missing".to_string(), megabytes);
        let limit = limit.map_or("-".to_string(), megabytes);
        table.push_str(&format!("| {name} | {size} | {limit} |\n"));
    }
    table
}

/// Formats a byte count as decimal megabytes with two decimals.
///
/// # Arguments
/// * `bytes` - The byte count.
///
/// # Returns
/// The formatted value.
fn megabytes(bytes: u64) -> String {
    format!("{:.2}", bytes as f64 / 1_000_000.0)
}

/// Appends the table to the GitHub Actions step summary when running in CI.
///
/// # Arguments
/// * `table` - The Markdown table to append.
///
/// # Errors
/// Returns an error when the summary file exists but cannot be written.
fn write_step_summary(table: &str) -> XResult<()> {
    let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") else {
        return Ok(());
    };
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .map_err(io_context("open step summary"))?;
    writeln!(file, "### Rustle size report\n\n{table}").map_err(io_context("write step summary"))
}

/// Returns the total size in bytes of the regular files under a directory.
///
/// # Arguments
/// * `path` - Directory to measure; symbolic links are not followed.
///
/// # Errors
/// Returns an error when a directory entry cannot be read.
fn dir_size(path: &Path) -> XResult<u64> {
    let mut total = 0;
    for entry in fs::read_dir(path).map_err(io_context(format!("read {}", path.display())))? {
        let entry = entry.map_err(io_context("read entry"))?;
        let meta = entry.metadata().map_err(io_context("read metadata"))?;
        if meta.is_dir() {
            total += dir_size(&entry.path())?;
        } else if meta.is_file() {
            total += meta.len();
        }
    }
    Ok(total)
}
