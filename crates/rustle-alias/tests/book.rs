#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rustle_alias::{
    Alias, AliasFs, Creation, FsError, FsErrorKind, Problem, RC_LINE, RcRemoval, RcShell, RcState,
    RcTarget, SaveError, aliases_path, bash_rc, delete, load, offer_rc, rc_candidates, rc_state,
    rc_status, rc_targets, remove_rc_lines, save, set_rc, with_rc_line, without_rc_line, zsh_rc,
};

#[derive(Default)]
struct MemoryFs {
    files: RefCell<HashMap<PathBuf, String>>,
    links: HashMap<PathBuf, PathBuf>,
    locked: HashSet<PathBuf>,
    writes: RefCell<Vec<(PathBuf, Creation)>>,
}

impl MemoryFs {
    fn with(files: &[(&str, &str)]) -> Self {
        let fs = Self::default();
        for (path, text) in files {
            fs.files
                .borrow_mut()
                .insert(PathBuf::from(path), (*text).to_string());
        }
        fs
    }

    fn text(&self, path: &str) -> Option<String> {
        self.files.borrow().get(Path::new(path)).cloned()
    }
}

impl AliasFs for MemoryFs {
    fn read(&self, path: &Path) -> Result<Option<String>, FsError> {
        Ok(self.files.borrow().get(&self.resolve(path)).cloned())
    }

    fn write(&self, path: &Path, text: &str, creation: Creation) -> Result<(), FsError> {
        let real = self.resolve(path);
        if self.locked.contains(&real) {
            return Err(FsError {
                path: real,
                kind: FsErrorKind::Denied,
                message: "read-only".to_string(),
            });
        }
        self.writes.borrow_mut().push((real.clone(), creation));
        self.files.borrow_mut().insert(real, text.to_string());
        Ok(())
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        self.links
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.to_path_buf())
    }
}

const HOME: &str = "/home/k";

fn home() -> &'static Path {
    Path::new(HOME)
}

fn alias(name: &str, value: &str) -> Alias {
    Alias::new(name, value, None)
}

#[test]
fn rc_lines_are_added_once_and_removed_byte_for_byte() {
    let original = "export PATH=/opt/bin:$PATH\n# alias old='x'\n";
    let added = with_rc_line(original);
    assert_eq!(added, format!("{original}{RC_LINE}\n"));
    assert_eq!(with_rc_line(&added), added);
    assert_eq!(without_rc_line(&added), original);
    assert_eq!(with_rc_line(""), format!("{RC_LINE}\n"));
    assert_eq!(
        with_rc_line("no newline"),
        format!("no newline\n{RC_LINE}\n")
    );
    assert_eq!(without_rc_line(&with_rc_line("no newline")), "no newline\n");
    let commented = format!("# {RC_LINE}\n");
    assert_eq!(rc_state(Some(&commented)), RcState::Absent);
    assert_eq!(without_rc_line(&commented), commented);
    assert_eq!(with_rc_line(&commented), format!("{commented}{RC_LINE}\n"));
    assert_eq!(rc_state(None), RcState::Missing);
    assert_eq!(rc_state(Some("")), RcState::Absent);
    assert_eq!(rc_state(Some(&added)), RcState::Installed);
    let manual = "source ~/.config/rustle/aliases.sh\n";
    assert_eq!(rc_state(Some(manual)), RcState::Manual);
    assert_eq!(
        rc_state(Some("# source ~/.config/rustle/aliases.sh\n")),
        RcState::Absent
    );
    assert_eq!(
        rc_state(Some(&format!("{manual}{RC_LINE}\n"))),
        RcState::Installed
    );
}

#[test]
fn startup_files_follow_zdotdir_and_what_bash_login_shells_read() {
    assert_eq!(zsh_rc(home(), None), Path::new("/home/k/.zshrc"));
    assert_eq!(
        zsh_rc(home(), Some(Path::new("/home/k/.zsh"))),
        Path::new("/home/k/.zsh/.zshrc")
    );
    let files = |entries: &'static [(&'static str, &'static str)]| {
        move |path: &Path| {
            entries
                .iter()
                .find(|(name, _)| home().join(name) == path)
                .map(|(_, text)| (*text).to_string())
        }
    };
    let cases: [(&[(&str, &str)], &str); 6] = [
        (&[], ".bash_profile"),
        (&[(".bash_profile", "export X=1\n")], ".bash_profile"),
        (
            &[(".bash_profile", "[ -r ~/.bashrc ] && . ~/.bashrc\n")],
            ".bashrc",
        ),
        (
            &[(".bash_login", "x\n"), (".profile", ". ~/.bashrc\n")],
            ".bash_login",
        ),
        (&[(".profile", ". \"$HOME/.cargo/env\"\n")], ".profile"),
        (
            &[
                (".profile", "if [ -f ~/.bashrc ]; then . ~/.bashrc; fi\n"),
                (".bashrc", ""),
            ],
            ".bashrc",
        ),
    ];
    for (entries, expected) in cases {
        assert_eq!(
            bash_rc(home(), &files(entries)),
            home().join(expected),
            "{entries:?}"
        );
    }
    let candidates = rc_candidates(home(), Some(home()));
    assert_eq!(candidates.len(), 5);
    assert_eq!(rc_candidates(home(), Some(Path::new("/z"))).len(), 6);
}

#[test]
fn saving_reads_the_file_again_and_writes_it_private() {
    let fs = MemoryFs::default();
    assert!(load(&fs, home()).unwrap().aliases().is_empty());
    let file = save(&fs, home(), None, alias("gs", "git status")).unwrap();
    assert_eq!(file.aliases().len(), 1);
    let path = aliases_path(home());
    assert_eq!(path, Path::new("/home/k/.config/rustle/aliases.sh"));
    assert_eq!(
        fs.writes.borrow().last().unwrap(),
        &(path.clone(), Creation::Private)
    );
    let edited = format!(
        "{}alias ext='added by hand'\n",
        fs.text("/home/k/.config/rustle/aliases.sh").unwrap()
    );
    fs.files.borrow_mut().insert(path.clone(), edited);
    let file = save(&fs, home(), None, alias("ll", "ls -la")).unwrap();
    let names: Vec<&str> = file
        .aliases()
        .iter()
        .map(|alias| alias.name.as_str())
        .collect();
    assert_eq!(names, ["gs", "ext", "ll"]);
    assert_eq!(
        save(&fs, home(), None, alias("gs", "again")),
        Err(SaveError::Invalid(vec![Problem::Duplicate]))
    );
    let writes = fs.writes.borrow().len();
    let file = delete(&fs, home(), "ext").unwrap();
    assert_eq!(file.aliases().len(), 2);
    delete(&fs, home(), "ext").unwrap();
    assert_eq!(
        fs.writes.borrow().len(),
        writes + 1,
        "deleting a missing alias writes nothing"
    );
}

#[test]
fn write_failures_come_back_and_leave_files_alone() {
    let mut fs = MemoryFs::with(&[("/home/k/.zshrc", "keep\n")]);
    fs.locked.insert(PathBuf::from("/home/k/.zshrc"));
    fs.locked.insert(aliases_path(home()));
    assert!(matches!(
        save(&fs, home(), None, alias("x", "y")),
        Err(SaveError::Fs(FsError {
            kind: FsErrorKind::Denied,
            ..
        }))
    ));
    let error = set_rc(&fs, Path::new("/home/k/.zshrc"), true).unwrap_err();
    assert_eq!(error.kind, FsErrorKind::Denied);
    assert_eq!(fs.text("/home/k/.zshrc").unwrap(), "keep\n");
}

#[test]
fn rc_targets_offer_bash_only_to_bash_users_and_follow_symlinks() {
    let fs = MemoryFs::with(&[("/home/k/.profile", "export X=1\n")]);
    let targets = rc_targets(&fs, home(), None, false);
    assert_eq!(
        targets,
        vec![RcTarget {
            shell: RcShell::Zsh,
            path: PathBuf::from("/home/k/.zshrc"),
        }]
    );
    let targets = rc_targets(&fs, home(), None, true);
    assert_eq!(targets[1].path, Path::new("/home/k/.profile"));
    let mut fs = MemoryFs::with(&[
        ("/home/k/dotfiles/zshrc", "export A=1\n"),
        ("/home/k/.bashrc", "alias x=y\n"),
    ]);
    fs.links.insert(
        PathBuf::from("/home/k/.zshrc"),
        PathBuf::from("/home/k/dotfiles/zshrc"),
    );
    let targets = rc_targets(&fs, home(), None, false);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[1].path, Path::new("/home/k/.bash_profile"));
    let status = rc_status(&fs, &targets[0]).unwrap();
    assert_eq!(status.real, Path::new("/home/k/dotfiles/zshrc"));
    assert_eq!(status.state, RcState::Absent);
    assert_eq!(rc_status(&fs, &targets[1]).unwrap().state, RcState::Missing);
    assert_eq!(
        set_rc(&fs, &targets[0].path, true).unwrap(),
        RcState::Installed
    );
    assert_eq!(
        fs.text("/home/k/dotfiles/zshrc").unwrap(),
        format!("export A=1\n{RC_LINE}\n")
    );
    assert!(
        fs.text("/home/k/.zshrc").is_none(),
        "the symlink stays a symlink"
    );
    assert_eq!(fs.writes.borrow().last().unwrap().1, Creation::Shared);
    assert_eq!(
        set_rc(&fs, &targets[0].path, false).unwrap(),
        RcState::Absent
    );
    assert_eq!(fs.text("/home/k/dotfiles/zshrc").unwrap(), "export A=1\n");
    assert_eq!(
        set_rc(&fs, &targets[1].path, false).unwrap(),
        RcState::Missing
    );
    assert!(
        fs.text("/home/k/.bash_profile").is_none(),
        "removing from a missing file creates nothing"
    );
    assert_eq!(
        set_rc(&fs, &targets[1].path, true).unwrap(),
        RcState::Installed
    );
    assert_eq!(
        fs.text("/home/k/.bash_profile").unwrap(),
        format!("{RC_LINE}\n")
    );
}

#[test]
fn purge_removes_marked_lines_once_per_real_file_and_keeps_manual_ones() {
    let mut fs = MemoryFs::with(&[
        ("/home/k/.zshrc", &format!("a\n{RC_LINE}\nb\n")),
        ("/home/k/.bashrc", "source ~/.config/rustle/aliases.sh\n"),
        ("/home/k/.profile", "plain\n"),
    ]);
    fs.links.insert(
        PathBuf::from("/home/k/.bash_profile"),
        PathBuf::from("/home/k/.zshrc"),
    );
    let report = remove_rc_lines(&fs, home(), None);
    assert_eq!(
        report,
        vec![
            RcRemoval::Removed(PathBuf::from("/home/k/.zshrc")),
            RcRemoval::KeptManual(PathBuf::from("/home/k/.bashrc")),
        ]
    );
    assert_eq!(fs.text("/home/k/.zshrc").unwrap(), "a\nb\n");
    assert_eq!(fs.text("/home/k/.profile").unwrap(), "plain\n");
    assert!(
        remove_rc_lines(&fs, home(), None)
            .iter()
            .all(|entry| matches!(entry, RcRemoval::KeptManual(_)))
    );
}

#[test]
fn the_startup_line_is_offered_with_the_first_alias_only() {
    let status = |state| rustle_alias::RcStatus {
        target: RcTarget {
            shell: RcShell::Zsh,
            path: PathBuf::from("/home/k/.zshrc"),
        },
        real: PathBuf::from("/home/k/.zshrc"),
        state,
    };
    assert!(offer_rc(0, 1, &[status(RcState::Absent)]));
    assert!(offer_rc(0, 1, &[status(RcState::Missing)]));
    assert!(!offer_rc(1, 2, &[status(RcState::Absent)]));
    assert!(!offer_rc(0, 0, &[status(RcState::Absent)]));
    assert!(!offer_rc(0, 1, &[status(RcState::Installed)]));
    assert!(!offer_rc(0, 1, &[status(RcState::Manual)]));
}
