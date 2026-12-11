use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::util::{VERSION, XResult, cargo, io_context, output, run, workspace_root};

pub const APP_NAME: &str = "Rustle.app";

/// Returns the file name of the disk image for the current version.
///
/// # Returns
/// The versioned arm64 disk image name.
pub fn dmg_name() -> String {
    format!("Rustle-{VERSION}-arm64.dmg")
}

/// Builds the release binary and assembles the ad-hoc signed application bundle.
///
/// # Returns
/// The path of `dist/Rustle.app`.
///
/// # Errors
/// Returns an error when building, copying, writing or signing fails.
pub fn bundle() -> XResult<PathBuf> {
    let root = workspace_root();
    run(cargo()
        .current_dir(&root)
        .args(["build", "--release", "-p", "rustle"]))?;
    let app = root.join("dist").join(APP_NAME);
    if app.exists() {
        fs::remove_dir_all(&app).map_err(io_context("remove previous bundle"))?;
    }
    let contents = app.join("Contents");
    fs::create_dir_all(contents.join("MacOS")).map_err(io_context("create MacOS dir"))?;
    fs::create_dir_all(contents.join("Resources")).map_err(io_context("create Resources dir"))?;
    fs::copy(
        root.join("target/release/rustle"),
        contents.join("MacOS/rustle"),
    )
    .map_err(io_context("copy binary"))?;
    let plist = fs::read_to_string(root.join("packaging/Info.plist"))
        .map_err(io_context("read Info.plist"))?
        .replace("__VERSION__", VERSION)
        .replace("__BUILD__", build_number(VERSION));
    fs::write(contents.join("Info.plist"), plist).map_err(io_context("write Info.plist"))?;
    fs::write(contents.join("PkgInfo"), "APPL????").map_err(io_context("write PkgInfo"))?;
    sign(&app, &root.join("packaging/Rustle.entitlements"))?;
    println!("bundle: {}", app.display());
    Ok(app)
}

/// Returns the numeric part of a version, as `CFBundleVersion` requires.
///
/// # Arguments
/// * `version` - A SemVer version such as `0.1.0-rc.1`.
///
/// # Returns
/// The version without its pre-release suffix, such as `0.1.0`.
fn build_number(version: &str) -> &str {
    version.split(['-', '+']).next().unwrap_or(version)
}

/// Signs a bundle ad hoc with the hardened runtime and verifies the signature.
///
/// # Arguments
/// * `app` - Path of the application bundle.
/// * `entitlements` - Path of the entitlements property list.
///
/// # Errors
/// Returns an error when `codesign` fails to sign or verify.
fn sign(app: &Path, entitlements: &Path) -> XResult<()> {
    run(Command::new("codesign")
        .args([
            "--force",
            "--options",
            "runtime",
            "--timestamp=none",
            "--sign",
            "-",
        ])
        .arg("--entitlements")
        .arg(entitlements)
        .arg(app))?;
    run(Command::new("codesign")
        .args(["--verify", "--strict", "--verbose=2"])
        .arg(app))
}

/// Builds the bundle and packs it into a compressed disk image with its checksum file.
///
/// # Returns
/// The path of the created disk image.
///
/// # Errors
/// Returns an error when bundling, staging, `hdiutil` or `shasum` fails.
pub fn dmg() -> XResult<PathBuf> {
    let app = bundle()?;
    let dist = workspace_root().join("dist");
    let staging = dist.join("dmg-staging");
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(io_context("remove staging"))?;
    }
    fs::create_dir_all(&staging).map_err(io_context("create staging"))?;
    run(Command::new("ditto").arg(&app).arg(staging.join(APP_NAME)))?;
    std::os::unix::fs::symlink("/Applications", staging.join("Applications"))
        .map_err(io_context("link Applications"))?;
    let name = dmg_name();
    let dmg = dist.join(&name);
    run(Command::new("hdiutil")
        .args([
            "create", "-volname", "Rustle", "-fs", "HFS+", "-format", "ULMO", "-ov",
        ])
        .arg("-srcfolder")
        .arg(&staging)
        .arg(&dmg))?;
    fs::remove_dir_all(&staging).map_err(io_context("remove staging"))?;
    let checksum = output(
        Command::new("shasum")
            .args(["-a", "256"])
            .arg(&name)
            .current_dir(&dist),
    )?;
    fs::write(dist.join(format!("{name}.sha256")), checksum)
        .map_err(io_context("write checksum"))?;
    println!("dmg: {}", dmg.display());
    Ok(dmg)
}

#[cfg(test)]
mod tests {
    use super::build_number;

    #[test]
    fn bundle_version_drops_the_pre_release_suffix() {
        assert_eq!(build_number("0.1.0-rc.1"), "0.1.0");
        assert_eq!(build_number("0.1.0+abc"), "0.1.0");
        assert_eq!(build_number("1.2.3"), "1.2.3");
    }
}
