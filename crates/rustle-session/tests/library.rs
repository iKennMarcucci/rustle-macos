#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use rustle_session::{
    Library, NewSession, PaneKey, PaneRecord, PaneTree, RECORDED_LINES, Redactor, Retention,
    SessionChange, SessionState, Snapshot, SplitAxis, StoreError, Tracker, pane_blocks, recordable,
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
    library
        .update(&uid(1), SessionChange::Layout(tree.to_layout()))
        .unwrap();
    library
        .update(
            &uid(1),
            SessionChange::Pane(PaneRecord {
                key: right,
                cwd: "/tmp".to_string(),
                shell: "zsh".to_string(),
                suggestions: true,
            }),
        )
        .unwrap();
    library
        .record(
            &uid(1),
            PaneKey(1),
            block("ls", "a b\r\n"),
            Some("main"),
            2_000,
        )
        .unwrap();
    library
        .record(
            &uid(1),
            right,
            block("export TOKEN=abc", "token=xyz\r\n"),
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
        .record(&uid(2), PaneKey(1), block("cargo test", ""), None, 5_000)
        .unwrap();
    library
        .rename(&uid(1), Some("  deploy internal-host "))
        .unwrap();
    library.pin(&uid(1), true).unwrap();
    library
        .update(
            &uid(2),
            SessionChange::Title("vim internal-host".to_string()),
        )
        .unwrap();
    library
        .set_state(&uid(2), SessionState::Closed, 6_000)
        .unwrap();
    let list = library.list().unwrap();
    assert_eq!(list[0].display_title(), "deploy *************");
    assert!(list[0].pinned);
    assert_eq!(list[1].display_title(), "vim *************");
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
    for seed in [2, 3] {
        library
            .record(&uid(seed), PaneKey(1), block("ls", "a\r\n"), None, 1)
            .unwrap();
    }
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
        .record(&uid(1), PaneKey(1), block("ls", "a\r\n"), None, 1_000)
        .unwrap();
    library
        .record(&uid(2), PaneKey(1), block("ls", "a\r\n"), None, 100_000)
        .unwrap();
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
            block("yes", &"y\r\n".repeat(100)),
            None,
            100_001,
        )
        .unwrap();
    assert_eq!(library.store().trims, vec![(uid(2), 200)]);
}

#[test]
fn long_blocks_keep_only_their_last_lines() {
    let output: String = (0..RECORDED_LINES + 5)
        .map(|index| format!("line {index}\r\n"))
        .collect();
    let full = block("seq", &output);
    assert!(full.lines.len() > RECORDED_LINES);
    let copy = recordable(&full);
    assert_eq!(copy.lines.len(), RECORDED_LINES);
    assert_eq!(
        copy.lines.last().unwrap().text(),
        full.lines.last().unwrap().text()
    );
    assert_eq!(copy.info, full.info);
    let mut library = library(Retention::default());
    open(&mut library, 1, "zsh");
    library.record(&uid(1), PaneKey(1), full, None, 1).unwrap();
    let restored = library.load(&uid(1)).unwrap().unwrap();
    assert_eq!(restored.blocks[0].1.lines.len(), RECORDED_LINES);
}

#[test]
fn the_tracker_sends_only_what_changed() {
    let pane = |key: u32, cwd: &str| PaneRecord {
        key: PaneKey(key),
        cwd: cwd.to_string(),
        shell: "/bin/zsh".to_string(),
        suggestions: true,
    };
    let first = Snapshot {
        title: "zsh".to_string(),
        layout: "1".to_string(),
        panes: vec![pane(1, "/tmp")],
    };
    let (mut tracker, session) = Tracker::new(uid(4), &first, 77);
    assert_eq!(tracker.uid(), uid(4));
    assert_eq!(session.title, "zsh");
    assert_eq!(session.layout, "1");
    assert_eq!(session.created_ms, 77);
    assert_eq!(
        tracker.changes(first.clone()),
        vec![SessionChange::Pane(pane(1, "/tmp"))]
    );
    assert!(tracker.changes(first.clone()).is_empty());
    let second = Snapshot {
        title: "vim".to_string(),
        layout: "h(0.5000,1,2)".to_string(),
        panes: vec![pane(1, "/tmp"), pane(2, "/usr")],
    };
    assert_eq!(
        tracker.changes(second.clone()),
        vec![
            SessionChange::Title("vim".to_string()),
            SessionChange::Layout("h(0.5000,1,2)".to_string()),
            SessionChange::Pane(pane(2, "/usr")),
        ]
    );
    let moved = Snapshot {
        panes: vec![pane(1, "/var"), pane(2, "/usr")],
        ..second
    };
    assert_eq!(
        tracker.changes(moved),
        vec![SessionChange::Pane(pane(1, "/var"))]
    );
}

#[test]
fn closed_sessions_without_commands_leave_no_history() {
    let mut library = library(Retention::default());
    open(&mut library, 1, "zsh");
    open(&mut library, 2, "zsh");
    open(&mut library, 3, "zsh");
    open(&mut library, 4, "zsh");
    library
        .record(&uid(2), PaneKey(1), block("ls", "a\r\n"), None, 2_000)
        .unwrap();
    library.rename(&uid(3), Some("notes")).unwrap();
    library.pin(&uid(4), true).unwrap();
    library
        .set_state(&uid(1), SessionState::Closed, 3_000)
        .unwrap();
    library
        .set_state(&uid(2), SessionState::Closed, 3_000)
        .unwrap();
    library
        .set_state(&uid(3), SessionState::Closed, 3_000)
        .unwrap();
    assert!(!library.store().sessions.contains_key(&uid(1)));
    assert!(library.store().sessions.contains_key(&uid(2)));
    assert!(library.store().sessions.contains_key(&uid(3)));
    open(&mut library, 5, "zsh");
    let report = library.startup(4_000).unwrap();
    assert_eq!(report.sessions, 1);
    assert!(!library.store().sessions.contains_key(&uid(5)));
    assert!(library.store().sessions.contains_key(&uid(4)));
    assert_eq!(library.list().unwrap().len(), 3);
}

#[test]
fn restored_blocks_go_to_their_panes_and_keep_the_newest_lines() {
    let mut tree = PaneTree::new();
    let right = tree.split(PaneKey(1), SplitAxis::Horizontal).unwrap();
    let blocks = vec![
        (PaneKey(1), block("one", "a\r\nb\r\nc\r\n")),
        (right, block("two", "d\r\n")),
        (PaneKey(9), block("lost", "e\r\n")),
        (PaneKey(1), block("three", "f\r\ng\r\n")),
        (right, block("huge", &"h\r\n".repeat(8))),
    ];
    let groups = pane_blocks(&tree, blocks.clone(), 4);
    let names: Vec<(PaneKey, Vec<&str>)> = groups
        .iter()
        .map(|(key, group)| {
            (
                *key,
                group
                    .iter()
                    .map(|block| block.info.command.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        names,
        vec![(PaneKey(1), vec!["lost", "three"]), (right, vec!["huge"])]
    );
    let all = pane_blocks(&tree, blocks, 100);
    assert_eq!(all[0].1.len(), 3);
    assert_eq!(all[1].1.len(), 2);
    assert!(
        pane_blocks(&PaneTree::new(), Vec::new(), 10)[0]
            .1
            .is_empty()
    );
}

#[test]
fn a_resumed_tracker_sends_everything_once() {
    let snapshot = Snapshot {
        title: "zsh".to_string(),
        layout: PaneTree::new().to_layout(),
        panes: vec![PaneRecord {
            key: PaneKey(1),
            cwd: "/tmp".to_string(),
            shell: "zsh".to_string(),
            suggestions: true,
        }],
    };
    let mut tracker = Tracker::resume(uid(3));
    assert_eq!(tracker.uid(), uid(3));
    let changes = tracker.changes(snapshot.clone());
    assert_eq!(changes.len(), 3);
    assert!(matches!(changes[0], SessionChange::Title(_)));
    assert!(matches!(changes[1], SessionChange::Layout(_)));
    assert!(matches!(changes[2], SessionChange::Pane(_)));
    assert!(tracker.changes(snapshot).is_empty());
}
