#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use rustle_session::{
    Library, NewSession, PaneKey, PaneRecord, PaneTree, Redactor, Retention, SessionState,
    SplitAxis, StoreError,
};
use support::{MemoryStore, block, uid};

fn library(retention: Retention) -> Library<MemoryStore> {
    Library::new(
        MemoryStore::default(),
        Redactor::new(vec!["internal-host".to_string()]),
        retention,
    )
}

fn open(library: &mut Library<MemoryStore>, seed: u8, title: &str) {
    library
        .open(NewSession {
            uid: uid(seed),
            title: title.to_string(),
            layout: PaneTree::new().to_layout(),
            created_ms: 1_000,
        })
        .unwrap();
}

#[test]
fn recorded_blocks_are_redacted_and_load_back_with_layout_and_history() {
    let mut library = library(Retention::default());
    open(&mut library, 1, "ssh internal-host");
    let mut tree = PaneTree::new();
    let right = tree.split(PaneKey(1), SplitAxis::Horizontal).unwrap();
    library.set_layout(&uid(1), &tree).unwrap();
    library
        .set_pane(
            &uid(1),
            PaneRecord {
                key: right,
                cwd: "/tmp".to_string(),
                shell: "zsh".to_string(),
            },
        )
        .unwrap();
    library
        .record(
            &uid(1),
            PaneKey(1),
            &block("ls", "a b\r\n"),
            Some("main"),
            2_000,
        )
        .unwrap();
    library
        .record(
            &uid(1),
            right,
            &block("export TOKEN=abc", "token=xyz\r\n"),
            None,
            3_000,
        )
        .unwrap();
    let stored = &library.store().sessions[&uid(1)];
    assert_eq!(stored.summary.title, "ssh *************");
    assert_eq!(stored.summary.last_active_ms, 3_000);
    assert_eq!(stored.commands[0].0.branch.as_deref(), Some("main"));
    assert_eq!(stored.commands[1].0.text, "export TOKEN=***");
    assert_eq!(stored.commands[1].0.pane, right);
    let restored = library.load(&uid(1)).unwrap().unwrap();
    assert_eq!(restored.tree, tree);
    assert_eq!(restored.panes[0].cwd, "/tmp");
    assert_eq!(restored.history, vec!["ls", "export TOKEN=***"]);
    assert_eq!(restored.blocks.len(), 2);
    assert_eq!(restored.blocks[1].0, right);
    assert_eq!(restored.blocks[1].1.lines[0].text(), "token=***");
    assert!(library.load(&uid(9)).unwrap().is_none());
}

#[test]
fn names_pins_states_and_search_go_through_the_store() {
    let mut library = library(Retention::default());
    open(&mut library, 1, "zsh");
    open(&mut library, 2, "bash");
    library
        .record(&uid(2), PaneKey(1), &block("cargo test", ""), None, 5_000)
        .unwrap();
    library
        .rename(&uid(1), Some("  deploy internal-host "))
        .unwrap();
    library.pin(&uid(1), true).unwrap();
    library.set_title(&uid(2), "vim").unwrap();
    library
        .set_state(&uid(2), SessionState::Closed, 6_000)
        .unwrap();
    let list = library.list().unwrap();
    assert_eq!(list[0].display_title(), "deploy *************");
    assert!(list[0].pinned);
    assert_eq!(list[1].display_title(), "vim");
    assert_eq!(list[1].state, SessionState::Closed);
    assert_eq!(list[1].last_active_ms, 6_000);
    assert_eq!(library.search("CARGO").unwrap(), vec![uid(2)]);
    assert_eq!(library.search("deploy").unwrap(), vec![uid(1)]);
    library.rename(&uid(1), Some("   ")).unwrap();
    assert_eq!(library.list().unwrap()[0].display_title(), "zsh");
    assert_eq!(library.pin(&uid(7), true), Err(StoreError::UnknownSession));
}

#[test]
fn delete_history_keeps_open_sessions() {
    let mut library = library(Retention::default());
    open(&mut library, 1, "a");
    open(&mut library, 2, "b");
    open(&mut library, 3, "c");
    library.set_state(&uid(2), SessionState::Closed, 1).unwrap();
    library.set_state(&uid(3), SessionState::Closed, 1).unwrap();
    let report = library.delete_history().unwrap();
    assert_eq!(report.sessions, 2);
    assert_eq!(library.usage().unwrap().sessions, 1);
    assert_eq!(library.delete(&[uid(1), uid(9)]).unwrap().sessions, 1);
}

#[test]
fn limits_apply_at_startup_and_while_recording() {
    let retention = Retention {
        max_age: Duration::from_secs(60),
        max_sessions: 10,
        max_session_bytes: 200,
        max_total_bytes: 1 << 30,
    };
    let mut library = library(retention);
    open(&mut library, 1, "old");
    open(&mut library, 2, "new");
    library
        .set_state(&uid(2), SessionState::Open, 100_000)
        .unwrap();
    let report = library.startup(100_000).unwrap();
    assert_eq!(library.store().reconciled, 1);
    assert_eq!(report.sessions, 1);
    assert!(library.store().sessions.contains_key(&uid(2)));
    library
        .set_state(&uid(2), SessionState::Open, 100_000)
        .unwrap();
    library
        .record(
            &uid(2),
            PaneKey(1),
            &block("yes", &"y\r\n".repeat(100)),
            None,
            100_001,
        )
        .unwrap();
    assert_eq!(library.store().trims, vec![(uid(2), 200)]);
}
