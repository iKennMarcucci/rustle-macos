#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_editor::{Editor, History, Motion, Search, Walk};

fn history(entries: &[&str]) -> History {
    let mut history = History::new();
    for entry in entries {
        history.push(entry);
    }
    history
}

#[test]
fn history_skips_blank_text_and_repeats_of_the_newest_entry() {
    let history = history(&["ls", "ls", "  ", "", "cd /tmp", "ls"]);
    assert_eq!(history.len(), 3);
    assert_eq!(history.get(0), Some("ls"));
    assert_eq!(history.get(2), Some("ls"));
    assert_eq!(history.get(3), None);
}

#[test]
fn history_keeps_the_newest_ten_thousand_entries() {
    let mut history = History::new();
    for index in 0..10_005 {
        history.push(&format!("echo {index}"));
    }
    assert_eq!(history.len(), 10_000);
    assert_eq!(history.get(0), Some("echo 5"));
}

#[test]
fn matches_are_newest_first_case_insensitive_and_unique() {
    let history = history(&["Git status", "ls", "git diff", "git status", "make", "ls"]);
    assert_eq!(history.matches("GIT"), vec![3, 2, 0]);
    assert_eq!(history.matches("st"), vec![3, 0]);
    assert_eq!(history.matches(""), vec![5, 4, 3, 2, 0]);
    assert!(history.matches("cargo").is_empty());
}

#[test]
fn extensions_come_from_the_newest_longer_entry_with_the_prefix() {
    let history = history(&["git status", "git commit -m 'first'", "ls -la", "git co"]);
    assert_eq!(history.extension("git c"), Some("o"));
    assert_eq!(history.extension("git co"), Some("mmit -m 'first'"));
    assert_eq!(history.extension("git s"), Some("tatus"));
    assert_eq!(history.extension("ls -la"), None);
    assert_eq!(history.extension("Git"), None);
    assert_eq!(history.extension(" "), None);
    assert_eq!(history.extension(""), None);
}

#[test]
fn walking_back_and_forward_restores_the_draft() {
    let history = history(&["one", "two"]);
    let mut walk = Walk::default();
    assert!(!walk.active());
    assert_eq!(walk.back(&history, "draft"), Some("two".to_string()));
    assert_eq!(walk.back(&history, "two"), Some("one".to_string()));
    assert_eq!(walk.back(&history, "one"), None);
    assert_eq!(walk.forward(&history), Some("two".to_string()));
    assert_eq!(walk.forward(&history), Some("draft".to_string()));
    assert!(!walk.active());
    assert_eq!(walk.forward(&history), None);
    assert_eq!(Walk::default().back(&History::new(), "x"), None);
}

#[test]
fn search_moves_between_matches() {
    let history = history(&["cargo build", "ls", "cargo test", "cargo run"]);
    let mut search = Search::new(&history);
    assert_eq!(search.current(&history), Some("cargo run"));
    search.set_query(&history, "cargo");
    assert_eq!(search.query(), "cargo");
    assert_eq!(search.matches(), &[3, 2, 0]);
    search.newer();
    assert_eq!(search.selected(), 0);
    search.older();
    search.older();
    search.older();
    assert_eq!(search.current(&history), Some("cargo build"));
    search.newer();
    assert_eq!(search.current(&history), Some("cargo test"));
    search.select(9);
    assert_eq!(search.current(&history), Some("cargo build"));
    search.select(1);
    assert_eq!(search.current(&history), Some("cargo test"));
    search.set_query(&history, "zzz");
    search.select(3);
    assert_eq!(search.current(&history), None);
}

#[test]
fn editor_arrows_move_through_lines_before_history() {
    let mut history = history(&["echo one", "cat <<EOF\nhi\nEOF"]);
    let mut editor = Editor::new();
    editor.buffer_mut().insert("draft");
    editor.up(&history, false);
    assert_eq!(editor.buffer().text(), "cat <<EOF\nhi\nEOF");
    editor.up(&history, false);
    assert_eq!(editor.buffer().position(editor.buffer().cursor()), (1, 2));
    editor.up(&history, false);
    editor.up(&history, false);
    assert_eq!(editor.buffer().text(), "echo one");
    editor.up(&history, false);
    assert_eq!(editor.buffer().cursor(), 0);
    editor.down(&history, false);
    assert_eq!(editor.buffer().text(), "cat <<EOF\nhi\nEOF");
    editor.buffer_mut().move_to(Motion::Start, false);
    editor.down(&history, false);
    editor.down(&history, false);
    editor.down(&history, false);
    assert_eq!(editor.buffer().text(), "draft");
    editor.up(&history, true);
    assert_eq!(editor.buffer().selected_text(), "draft");
    assert_eq!(editor.submit(&mut history), "draft");
    assert!(editor.buffer().is_empty());
    assert_eq!(history.get(2), Some("draft"));
    editor.accept("make");
    assert_eq!(editor.buffer().text(), "make");
    editor.down(&history, false);
    assert_eq!(editor.buffer().text(), "make");
}

#[test]
fn older_entries_go_below_and_keep_the_walk_and_search_in_place() {
    let mut history = history(&["git status", "make"]);
    let mut editor = Editor::new();
    editor.up(&history, false);
    assert_eq!(editor.buffer().text(), "make");
    let revision = history.revision();
    let added = history.prepend(vec![
        "ls".to_string(),
        "ls".to_string(),
        " ".to_string(),
        "cargo test".to_string(),
        "git status".to_string(),
    ]);
    assert_eq!(added, 2);
    assert_ne!(history.revision(), revision);
    assert_eq!(
        (0..history.len())
            .map(|index| history.get(index).unwrap())
            .collect::<Vec<_>>(),
        vec!["ls", "cargo test", "git status", "make"]
    );
    editor.history_grew(added);
    editor.up(&history, false);
    assert_eq!(editor.buffer().text(), "git status");
    editor.up(&history, false);
    assert_eq!(editor.buffer().text(), "cargo test");
    assert_eq!(history.prepend(Vec::new()), 0);

    let mut full = History::new();
    for index in 0..10_000 {
        full.push(&format!("cmd {index}"));
    }
    assert_eq!(full.prepend(vec!["old".to_string()]), 0);
    let mut partial = History::new();
    partial.push("new");
    let older = (0..10_005).map(|index| format!("old {index}")).collect();
    assert_eq!(partial.prepend(older), 9_999);
    assert_eq!(partial.get(0), Some("old 6"));
    assert_eq!(partial.get(9_999), Some("new"));
}

#[test]
fn the_search_session_starts_from_the_text_and_accepts_into_the_editor() {
    let mut history = history(&["cargo build", "ls", "cargo test"]);
    let mut editor = Editor::new();
    editor.buffer_mut().insert("car");
    editor.open_search(&history);
    assert!(editor.searching());
    assert_eq!(editor.input().selected_text(), "car");
    editor.input_mut().insert("bu");
    {
        let (search, query) = editor.search(&history).unwrap();
        assert_eq!(query.text(), "bu");
        assert_eq!(search.matches(), &[0]);
    }
    editor.input_mut().select_all();
    editor.input_mut().insert("CARGO");
    editor.search(&history).unwrap().0.older();
    let added = history.prepend(vec!["cargo fmt".to_string()]);
    editor.history_grew(added);
    {
        let (search, _) = editor.search(&history).unwrap();
        assert_eq!(search.matches().len(), 3);
        assert_eq!(search.current(&history), Some("cargo build"));
    }
    assert!(editor.accept_search(&history));
    assert!(!editor.searching());
    assert_eq!(editor.buffer().text(), "cargo build");
    assert_eq!(editor.input().text(), "cargo build");

    editor.buffer_mut().insert("\nmore");
    editor.open_search(&history);
    assert_eq!(editor.input().text(), "");
    editor.input_mut().insert("nothing like it");
    assert!(!editor.accept_search(&history));
    assert_eq!(editor.buffer().text(), "cargo build\nmore");
    editor.open_search(&history);
    editor.close_search();
    assert_eq!(editor.buffer().text(), "cargo build\nmore");
    editor.open_search(&history);
    editor.submit(&mut history);
    assert!(!editor.searching());
}
