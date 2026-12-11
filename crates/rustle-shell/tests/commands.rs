#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use rustle_shell::{CommandIndex, Dialect, PathScanner, ShellMetadata, analyze};

const ZSH: Dialect = Dialect {
    zsh: true,
    comments: false,
};

#[derive(Default)]
struct FakeScanner {
    scanned: RefCell<Vec<PathBuf>>,
}

impl PathScanner for FakeScanner {
    fn executables(&self, directory: &Path) -> Vec<String> {
        self.scanned.borrow_mut().push(directory.to_path_buf());
        match directory.to_str() {
            Some("/usr/bin") => vec!["git".into(), "ls".into(), "Python3".into()],
            Some("/opt/homebrew/bin") => vec!["rg".into()],
            _ => Vec::new(),
        }
    }

    fn is_directory(&self, path: &Path) -> bool {
        path == Path::new("/home/projects") || path == Path::new("/home/..")
    }
}

fn metadata(options: &[&str]) -> ShellMetadata {
    ShellMetadata {
        aliases: vec![("ll".into(), "ls -l".into())],
        functions: vec!["mkcd".into()],
        builtins: vec!["cd".into(), "echo".into(), "noglob".into(), "true".into()],
        reserved: vec!["if".into(), "repeat".into()],
        suffix_aliases: vec!["md".into()],
        options: options.iter().map(|option| option.to_string()).collect(),
        path: "/usr/bin:/opt/homebrew/bin:relative::/usr/bin".into(),
        history_file: String::new(),
    }
}

fn unknown(index: &CommandIndex, text: &str, cursor: Option<usize>) -> Vec<String> {
    let analysis = analyze(text, ZSH);
    index
        .unknown(
            &analysis.commands,
            cursor,
            Some(Path::new("/home")),
            &FakeScanner::default(),
        )
        .into_iter()
        .map(|range| text[range].to_string())
        .collect()
}

#[test]
fn every_kind_of_command_is_known() {
    let scanner = FakeScanner::default();
    let index = CommandIndex::new(&metadata(&[]), &scanner);
    assert_eq!(
        *scanner.scanned.borrow(),
        vec![
            PathBuf::from("/usr/bin"),
            PathBuf::from("/opt/homebrew/bin")
        ]
    );
    for name in [
        "ll", "mkcd", "cd", "if", "repeat", "git", "rg", "python3", "PYTHON3", "notes.md",
    ] {
        assert!(index.knows(name), "{name}");
    }
    for name in ["gti", "md", ".md", "projects", "Ll"] {
        assert!(!index.knows(name), "{name}");
    }
}

#[test]
fn lint_flags_only_unknown_command_words() {
    let index = CommandIndex::new(&metadata(&[]), &FakeScanner::default());
    let text = "ll | rg x && gti status; ./run.sh; ~/bin/x; $EDITOR f; noglob ls *; FOO=1 nope; if true; then mkcd a; fi; echo gti";
    assert_eq!(unknown(&index, text, None), vec!["gti", "nope"]);
    assert_eq!(
        unknown(&index, "projects; ..; ~", None),
        vec!["projects", "..", "~"]
    );
}

#[test]
fn the_word_being_typed_is_not_flagged() {
    let index = CommandIndex::new(&metadata(&[]), &FakeScanner::default());
    assert!(unknown(&index, "gi", Some(2)).is_empty());
    assert!(unknown(&index, "gi status", Some(1)).is_empty());
    assert_eq!(unknown(&index, "gi status", Some(4)), vec!["gi"]);
    assert_eq!(unknown(&index, "gi; x", Some(5)), vec!["gi"]);
}

#[test]
fn autocd_accepts_directories() {
    let index = CommandIndex::new(&metadata(&["autocd"]), &FakeScanner::default());
    assert_eq!(
        unknown(&index, "projects; ..; ~; nowhere", None),
        vec!["nowhere"]
    );
}

#[test]
fn an_empty_index_knows_nothing() {
    let index = CommandIndex::default();
    assert!(!index.knows("ls"));
    assert_eq!(unknown(&index, "ls; /bin/ls", None), vec!["ls"]);
}
