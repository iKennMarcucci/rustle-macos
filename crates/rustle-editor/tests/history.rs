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
    search.set_query(&history, "zzz");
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
