#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rustle_editor::complete::{
    CommandEntry, Commands, Completion, FileEntry, Kind, Quote, Request, Sources, complete, escape,
};
use rustle_editor::specs::{Arg, Generator, Opt, Spec, Suggestion, Templates};

struct Fake {
    commands: Commands,
    specs: HashMap<String, Arc<Spec>>,
    files: HashMap<String, Vec<FileEntry>>,
    outputs: HashMap<Vec<String>, Arc<str>>,
}

impl Sources for Fake {
    fn commands(&self) -> &Commands {
        &self.commands
    }

    fn spec(&self, key: &str) -> Option<Arc<Spec>> {
        self.specs.get(key).cloned()
    }

    fn files(&self, folder: &Path) -> Vec<FileEntry> {
        self.files
            .get(folder.to_str().unwrap())
            .cloned()
            .unwrap_or_default()
    }

    fn output(&self, script: &[String]) -> Option<Arc<str>> {
        self.outputs.get(script).cloned()
    }
}

fn s(text: &str) -> String {
    text.to_string()
}

fn entry(name: &str, kind: Kind, detail: Option<&str>) -> CommandEntry {
    CommandEntry {
        name: s(name),
        kind,
        detail: detail.map(s),
    }
}

fn file(name: &str, folder: bool) -> FileEntry {
    FileEntry {
        name: s(name),
        folder,
    }
}

fn option(names: &[&str], args: Vec<Arg>) -> Opt {
    Opt {
        names: names.iter().map(|name| s(name)).collect(),
        args,
        ..Opt::default()
    }
}

fn sub(names: &[&str]) -> Spec {
    Spec {
        names: names.iter().map(|name| s(name)).collect(),
        ..Spec::default()
    }
}

fn values(names: &[&str]) -> Vec<Suggestion> {
    names
        .iter()
        .map(|name| Suggestion {
            names: vec![s(name)],
            ..Suggestion::default()
        })
        .collect()
}

fn git() -> Spec {
    let files = Arg {
        name: Some(s("pathspec")),
        variadic: true,
        templates: Templates {
            files: true,
            folders: true,
            history: false,
        },
        ..Arg::default()
    };
    let mut checkout = sub(&["checkout", "co"]);
    checkout.args = vec![Arg {
        name: Some(s("branch")),
        suggestions: values(&["-"]),
        generators: vec![Generator {
            script: vec![s("git"), s("branch")],
            split: Some(s("\n")),
            ..Generator::default()
        }],
        ..Arg::default()
    }];
    let mut commit = sub(&["commit"]);
    commit.options = vec![
        option(&["-m", "--message"], vec![Arg::default()]),
        option(&["-a", "--all"], vec![]),
        option(&["--amend"], vec![]),
    ];
    let mut add = sub(&["add"]);
    add.args = vec![files];
    let mut log = sub(&["log"]);
    log.options = vec![Opt {
        separator: Some(s("=")),
        ..option(
            &["--pretty"],
            vec![Arg {
                suggestions: values(&["oneline", "short"]),
                ..Arg::default()
            }],
        )
    }];
    let mut hidden = sub(&["secret"]);
    hidden.hidden = true;
    Spec {
        names: vec![s("git")],
        description: Some(s("The stupid content tracker")),
        options: vec![Opt {
            persistent: true,
            ..option(
                &["-C"],
                vec![Arg {
                    templates: Templates {
                        folders: true,
                        ..Templates::default()
                    },
                    ..Arg::default()
                }],
            )
        }],
        subcommands: vec![checkout, commit, add, log, hidden],
        additional: vec![Suggestion {
            names: vec![s("commit -m 'msg'")],
            insert: Some(s("commit -m '{cursor}'")),
            ..Suggestion::default()
        }],
        ..Spec::default()
    }
}

fn fake() -> Fake {
    let commands = Commands::from_entries(vec![
        entry("git", Kind::Command, None),
        entry("gia", Kind::Command, None),
        entry("gitk", Kind::Command, None),
        entry("grep", Kind::Command, None),
        entry("ll", Kind::Alias, Some("ls -la")),
        entry("ls", Kind::Command, None),
        entry("cd", Kind::Builtin, None),
        entry("Xcode", Kind::Command, None),
    ]);
    let mut dotnet = sub(&["dotnet"]);
    let mut build = sub(&["build"]);
    build.load = Some(s("dotnet/dotnet-build"));
    dotnet.subcommands = vec![build];
    let mut loaded = sub(&["build"]);
    loaded.options = vec![option(&["--configuration", "-c"], vec![Arg::default()])];
    let mut sudo = sub(&["sudo"]);
    sudo.args = vec![Arg {
        command: true,
        ..Arg::default()
    }];
    let specs = [
        ("git", git()),
        ("dotnet", dotnet),
        ("dotnet/dotnet-build", loaded),
        ("sudo", sudo),
    ]
    .into_iter()
    .map(|(key, spec)| (s(key), Arc::new(spec)))
    .collect();
    let files = [
        (
            "/w",
            vec![
                file("src", true),
                file("README.md", false),
                file(".env", false),
                file("my file.txt", false),
            ],
        ),
        (
            "/w/src",
            vec![file("main.rs", false), file("lib.rs", false)],
        ),
        ("/h", vec![file("Documents", true), file("Desktop", true)]),
    ]
    .into_iter()
    .map(|(folder, entries)| (s(folder), entries))
    .collect();
    Fake {
        commands,
        specs,
        files,
        outputs: HashMap::new(),
    }
}

fn run(text: &str) -> Option<Completion> {
    run_with(text, &fake())
}

fn run_with(text: &str, sources: &Fake) -> Option<Completion> {
    let request = Request {
        text,
        cursor: text.len(),
        cwd: Path::new("/w"),
        home: Path::new("/h"),
        comments: true,
    };
    complete(&request, sources)
}

fn labels(text: &str) -> Vec<String> {
    run(text)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.label)
        .collect()
}

fn inserts(text: &str) -> Vec<String> {
    run(text)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.insert)
        .collect()
}

#[test]
fn command_names_complete_with_kind_detail_and_spec_description() {
    let done = run("gi").unwrap();
    assert_eq!(done.range, 0..2);
    assert_eq!(done.items[0].label, "git");
    assert_eq!(done.items[0].insert, "git ");
    assert_eq!(
        done.items[0].detail.as_deref(),
        Some("The stupid content tracker")
    );
    assert_eq!(done.items[1].label, "gia");
    assert_eq!(done.items[2].label, "gitk");
    let alias = &run("l").unwrap().items[0];
    assert_eq!((alias.label.as_str(), alias.kind), ("ll", Kind::Alias));
    assert_eq!(alias.detail.as_deref(), Some("ls -la"));
    assert_eq!(labels("xc"), ["Xcode"]);
    assert_eq!(labels("ls; gi"), ["git", "gia", "gitk"]);
    assert_eq!(labels("FOO=1 BAR=2 gi"), ["git", "gia", "gitk"]);
    assert_eq!(labels("echo $(gi"), ["git", "gia", "gitk"]);
    assert_eq!(labels("sudo gi"), ["git", "gia", "gitk"]);
}

#[test]
fn subcommands_options_and_values_follow_the_spec() {
    let after_git = labels("git ");
    assert_eq!(
        after_git,
        ["add", "checkout", "commit", "log", "commit -m 'msg'"]
    );
    assert!(!after_git.contains(&s("secret")));
    assert!(!after_git.iter().any(|label| label.starts_with('-')));
    assert_eq!(labels("git co"), ["co", "commit", "commit -m 'msg'"]);
    assert_eq!(labels("sudo git ch"), ["checkout"]);
    assert_eq!(
        labels("git commit -"),
        ["-a, --all", "-C", "-m, --message", "--amend"]
    );
    assert_eq!(labels("git commit --a"), ["-a, --all", "--amend"]);
    assert_eq!(inserts("git commit --a"), ["--all ", "--amend "]);
    assert!(
        labels("git commit --amend -")
            .iter()
            .all(|label| label != "--amend")
    );
    assert!(run("git commit -m ").unwrap().items.is_empty());
    assert!(run("git commit -am ").unwrap().items.is_empty());
    assert!(run("git commit -- -").unwrap().items.is_empty());
    let checkout = run("git checkout ").unwrap();
    assert_eq!(checkout.items[0].label, "-");
    assert_eq!(checkout.generators[0].script, [s("git"), s("branch")]);
    assert_eq!(labels("dotnet build --c"), ["--configuration, -c"]);
    let additional = run("git commit").unwrap();
    assert!(
        additional
            .items
            .iter()
            .any(|item| item.label == "commit -m 'msg'"
                && item.insert == "commit -m ''"
                && item.caret == Some(11))
    );
}

#[test]
fn inline_option_values_replace_only_the_value() {
    let done = run("git log --pretty=o").unwrap();
    assert_eq!(done.range, 17..18);
    assert_eq!(done.items[0].insert, "oneline ");
    assert_eq!(inserts("git log --pr"), ["--pretty="]);
}

#[test]
fn paths_complete_with_folders_hidden_files_home_and_quoting() {
    assert_eq!(inserts("git add s"), ["src/"]);
    assert_eq!(labels("git add src/"), ["lib.rs", "main.rs"]);
    assert_eq!(inserts("git add src/m"), ["src/main.rs "]);
    assert!(!labels("cat ").contains(&s(".env")));
    assert_eq!(labels("cat ."), [".env"]);
    assert_eq!(inserts("cat my\\ f"), ["my\\ file.txt "]);
    let quoted = run("cat \"my f").unwrap();
    assert_eq!(quoted.style, Some(Quote::Double));
    assert_eq!(quoted.range, 4..9);
    assert_eq!(quoted.items[0].insert, "\"my file.txt\" ");
    assert_eq!(inserts("cat 'my"), ["'my file.txt' "]);
    assert_eq!(inserts("ls ~/Do"), ["~/Documents/"]);
    assert_eq!(labels("git -C "), ["src/"]);
    assert_eq!(labels("git commit -C "), ["src/"]);
    assert_eq!(labels("echo hi > R"), ["README.md"]);
    assert_eq!(labels("echo hi 2>R"), ["README.md"]);
    assert_eq!(inserts("./s"), ["./src/"]);
}

#[test]
fn comments_and_heredoc_bodies_have_no_completion() {
    assert!(run("ls # gi").is_none());
    assert!(run("cat <<EOF\ngi").is_none());
    assert_eq!(labels("echo a#b; gi"), ["git", "gia", "gitk"]);
}

#[test]
fn escaping_keeps_values_intact_for_the_shell() {
    assert_eq!(escape("a b", None, true), "a\\ b");
    assert_eq!(escape("~/x y", None, true), "~/x\\ y");
    assert_eq!(escape("#x", None, true), "\\#x");
    assert_eq!(escape("a#b=c", None, true), "a#b=c");
    assert_eq!(escape("it's", Some(Quote::Single), true), "\"it's\"");
    assert_eq!(escape("~/a $b", Some(Quote::Double), false), "~/\"a \\$b");
}

#[test]
fn generator_output_fills_values_in_output_order_once_it_arrives() {
    let waiting = run("git checkout ").unwrap();
    let branch = vec![s("git"), s("branch")];
    assert_eq!(
        waiting
            .generators
            .iter()
            .map(|generator| generator.script.clone())
            .collect::<Vec<_>>(),
        vec![branch.clone()]
    );
    assert_eq!(
        waiting
            .items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["-"]
    );
    let mut sources = fake();
    sources.outputs.insert(
        branch,
        Arc::from("zeta\nmain\n  \nalpha\nmain\nfeat/two words\n"),
    );
    let ready = run_with("git checkout ", &sources).unwrap();
    let names: Vec<&str> = ready.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(names, ["-", "zeta", "main", "alpha", "feat/two words"]);
    assert_eq!(ready.items[1].kind, Kind::Value);
    assert_eq!(ready.items[4].insert, "feat/two\\ words ");
    assert_eq!(
        ready.generators.len(),
        1,
        "cached generators are still listed for refresh"
    );
    let typed: Vec<String> = run_with("git checkout a", &sources)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.label)
        .collect();
    assert_eq!(typed, ["alpha"]);
    assert!(run("git add ").unwrap().generators.is_empty());
}
