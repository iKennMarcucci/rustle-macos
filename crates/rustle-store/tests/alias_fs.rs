#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rustle_alias::{
    Alias, AliasFs, Creation, FsErrorKind, MAX_FILE_BYTES, RcState, aliases_path, save, set_rc,
};
use rustle_store::FileAliasFs;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustle-alias-fs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn reads_text_and_refuses_what_is_not_a_small_text_file() {
    let dir = Dir::new();
    let fs_port = FileAliasFs;
    assert_eq!(fs_port.read(&dir.join("missing")).unwrap(), None);
    fs::write(dir.join("ok"), "alias a='b'\n").unwrap();
    assert_eq!(
        fs_port.read(&dir.join("ok")).unwrap().unwrap(),
        "alias a='b'\n"
    );
    fs::write(dir.join("limit"), "a".repeat(MAX_FILE_BYTES)).unwrap();
    assert_eq!(
        fs_port.read(&dir.join("limit")).unwrap().unwrap().len(),
        MAX_FILE_BYTES
    );
    fs::write(dir.join("big"), "a".repeat(MAX_FILE_BYTES + 1)).unwrap();
    assert_eq!(
        fs_port.read(&dir.join("big")).unwrap_err().kind,
        FsErrorKind::TooLarge
    );
    fs::write(dir.join("binary"), [0x61, 0xff, 0xfe]).unwrap();
    assert_eq!(
        fs_port.read(&dir.join("binary")).unwrap_err().kind,
        FsErrorKind::NotText
    );
    fs::create_dir(dir.join("folder")).unwrap();
    assert_eq!(
        fs_port.read(&dir.join("folder")).unwrap_err().kind,
        FsErrorKind::Other
    );
    fs::write(dir.join("locked"), "x").unwrap();
    fs::set_permissions(dir.join("locked"), Permissions::from_mode(0o000)).unwrap();
    let error = fs_port.read(&dir.join("locked")).unwrap_err();
    assert_eq!(error.kind, FsErrorKind::Denied);
    assert_eq!(error.path, dir.join("locked"));
}

#[test]
fn new_files_get_private_or_shared_modes_and_existing_ones_keep_theirs() {
    let dir = Dir::new();
    let fs_port = FileAliasFs;
    let private = dir.join("a/b/aliases.sh");
    fs_port.write(&private, "one\n", Creation::Private).unwrap();
    assert_eq!(fs::read_to_string(&private).unwrap(), "one\n");
    assert_eq!(mode(&private), 0o600);
    assert_eq!(mode(&dir.join("a/b")), 0o700);
    assert_eq!(mode(&dir.join("a")), 0o700);
    let shared = dir.join("rc");
    fs_port.write(&shared, "rc\n", Creation::Shared).unwrap();
    assert_eq!(mode(&shared), 0o644);
    fs::set_permissions(&shared, Permissions::from_mode(0o640)).unwrap();
    fs_port.write(&shared, "rc 2\n", Creation::Shared).unwrap();
    assert_eq!(mode(&shared), 0o640);
    fs_port.write(&private, "", Creation::Private).unwrap();
    assert_eq!(fs::read_to_string(&private).unwrap(), "");
    assert_eq!(names(&dir.0), ["a", "rc"]);
    assert_eq!(names(&dir.join("a/b")), ["aliases.sh"]);
}

#[test]
fn symlinks_are_followed_and_stay_symlinks() {
    let dir = Dir::new();
    let fs_port = FileAliasFs;
    fs::create_dir(dir.join("dotfiles")).unwrap();
    fs::write(dir.join("dotfiles/zshrc"), "export A=1\n").unwrap();
    fs::set_permissions(dir.join("dotfiles/zshrc"), Permissions::from_mode(0o600)).unwrap();
    symlink("dotfiles/zshrc", dir.join("middle")).unwrap();
    symlink(dir.join("middle"), dir.join(".zshrc")).unwrap();
    assert_eq!(
        fs_port.resolve(&dir.join(".zshrc")),
        dir.join("dotfiles/zshrc")
    );
    assert_eq!(
        fs_port.read(&dir.join(".zshrc")).unwrap().unwrap(),
        "export A=1\n"
    );
    assert_eq!(
        set_rc(&fs_port, &dir.join(".zshrc"), true).unwrap(),
        RcState::Installed
    );
    assert!(
        fs::symlink_metadata(dir.join(".zshrc"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::read_to_string(dir.join("dotfiles/zshrc"))
            .unwrap()
            .ends_with("# rustle-aliases\n")
    );
    assert_eq!(mode(&dir.join("dotfiles/zshrc")), 0o600);
    assert_eq!(
        set_rc(&fs_port, &dir.join(".zshrc"), false).unwrap(),
        RcState::Absent
    );
    assert_eq!(
        fs::read_to_string(dir.join("dotfiles/zshrc")).unwrap(),
        "export A=1\n"
    );
    symlink("nowhere/bashrc", dir.join(".bashrc")).unwrap();
    assert_eq!(fs_port.read(&dir.join(".bashrc")).unwrap(), None);
    fs::create_dir(dir.join("nowhere")).unwrap();
    fs_port
        .write(&dir.join(".bashrc"), "b\n", Creation::Shared)
        .unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("nowhere/bashrc")).unwrap(),
        "b\n"
    );
    symlink("loop-b", dir.join("loop-a")).unwrap();
    symlink("loop-a", dir.join("loop-b")).unwrap();
    assert!(fs_port.read(&dir.join("loop-a")).is_err());
}

#[test]
fn a_failed_write_changes_nothing_and_leaves_no_temporary_file() {
    let dir = Dir::new();
    let fs_port = FileAliasFs;
    fs::create_dir(dir.join("locked")).unwrap();
    fs::write(dir.join("locked/rc"), "keep\n").unwrap();
    fs::set_permissions(dir.join("locked"), Permissions::from_mode(0o500)).unwrap();
    let error = fs_port
        .write(&dir.join("locked/rc"), "new\n", Creation::Shared)
        .unwrap_err();
    assert_eq!(error.kind, FsErrorKind::Denied);
    assert_eq!(error.path, dir.join("locked/rc"));
    fs::set_permissions(dir.join("locked"), Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fs::read_to_string(dir.join("locked/rc")).unwrap(), "keep\n");
    assert_eq!(names(&dir.join("locked")), ["rc"]);
}

#[test]
fn saving_an_alias_creates_the_private_file_under_home() {
    let dir = Dir::new();
    let fs_port = FileAliasFs;
    let file = save(
        &fs_port,
        &dir.0,
        None,
        Alias::new("gs", "git status", Some("Status")),
    )
    .unwrap();
    assert_eq!(file.aliases().len(), 1);
    let path = aliases_path(&dir.0);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .ends_with("# Status\nalias gs='git status'\n")
    );
}
