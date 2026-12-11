#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rustle_core::color::Rgba;
use rustle_core::shell::{MarkerKind, encode_marker};
use rustle_session::{
    CommandRecord, Library, NewSession, PaneKey, PaneRecord, PaneTree, RESTORED_LINES, Redactor,
    Retention, SessionChange, SessionState, SessionStore, SessionUid, Snapshot, SplitAxis,
    StoreError, Tracker, pane_blocks,
};
use rustle_store::{
    FILE_HEADER, INDEX_FILE, ROTATE_AT, SqliteStore, crc32, decode_frame, encode_frame, purge,
};
use rustle_term::{Block, BlockKind, GridSize, Palette, Terminal, encode_block};

const NONCE: &str = "ffeeddccbbaa99887766554433221100";
const MARKER: &str = "QZXMARKERQZX";
static NEXT_ROOT: AtomicUsize = AtomicUsize::new(0);

struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustle-store-test-{}-{}",
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn uid(seed: u8) -> SessionUid {
    SessionUid::from_bytes([seed; 16])
}

fn block(command: &str, output: &str) -> Block {
    let palette = Palette {
        ansi: [Rgba::from_hex(0x808080); 16],
        foreground: Rgba::from_hex(0xE8EAED),
        background: Rgba::from_hex(0x0A0C0F),
        cursor: Rgba::from_hex(0x1597C1),
        link: Rgba::from_hex(0x3DB6E0),
    };
    let size = GridSize {
        columns: 80,
        rows: 6,
        cell_width: 8,
        cell_height: 16,
    };
    let mut term = Terminal::new(size, palette, 100_000);
    term.set_marker_nonce(NONCE);
    term.start_shell_blocks();
    let mut bytes = encode_marker(NONCE, MarkerKind::Ready, b"zsh");
    bytes.extend(encode_marker(NONCE, MarkerKind::State, b"/tmp"));
    bytes.extend(encode_marker(NONCE, MarkerKind::EditorReady, b""));
    bytes.extend(encode_marker(
        NONCE,
        MarkerKind::CommandStart,
        command.as_bytes(),
    ));
    term.feed(&bytes);
    term.feed(output.as_bytes());
    term.feed(&encode_marker(NONCE, MarkerKind::CommandEnd, b"0"));
    term.blocks().last().cloned().unwrap()
}

fn noisy_output(seed: u64, lines: usize) -> String {
    let mut state = seed;
    let mut text = String::new();
    for _ in 0..lines {
        for _ in 0..60 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            text.push(char::from(b'!' + ((state >> 33) % 90) as u8));
        }
        text.push_str("\r\n");
    }
    text
}

fn new_session(seed: u8) -> NewSession {
    NewSession {
        uid: uid(seed),
        title: format!("{MARKER} title {seed}"),
        layout: PaneTree::new().to_layout(),
        created_ms: 1_000,
    }
}

fn command(pane: u32, text: &str) -> CommandRecord {
    CommandRecord {
        pane: PaneKey(pane),
        kind: BlockKind::Command,
        text: text.to_string(),
        cwd: format!("/tmp/{MARKER}"),
        branch: Some(format!("{MARKER}-branch")),
        started_ms: 2_000,
        duration_ms: Some(5),
        exit: Some(0),
    }
}

fn fill(store: &mut SqliteStore, seed: u8, blocks: usize) {
    store.create(&new_session(seed)).unwrap();
    store
        .change(
            &uid(seed),
            &SessionChange::Pane(PaneRecord {
                key: PaneKey(1),
                cwd: format!("/tmp/{MARKER}"),
                shell: "zsh".to_string(),
                suggestions: true,
            }),
        )
        .unwrap();
    for index in 0..blocks {
        let text = format!("echo {MARKER} {index}");
        let bytes = encode_block(&block(&text, &format!("{MARKER} output {index}\r\n")));
        store
            .append(&uid(seed), &command(1, &text), &bytes)
            .unwrap();
    }
}

fn files_under(path: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).unwrap().flatten() {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn assert_absent(root: &Path, needle: &str) {
    let mut files = Vec::new();
    files_under(root, &mut files);
    for file in files {
        let bytes = fs::read(&file).unwrap();
        assert!(
            !contains(&bytes, needle.as_bytes()),
            "{} still holds {needle}",
            file.display()
        );
    }
}

fn assert_no_marker(root: &Path) {
    assert_absent(root, MARKER);
}

fn index_size(root: &Path) -> u64 {
    ["", "-wal"]
        .iter()
        .map(|suffix| {
            fs::metadata(root.join(format!("{INDEX_FILE}{suffix}"))).map_or(0, |meta| meta.len())
        })
        .sum()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn frames_roundtrip_and_reject_damage() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    let small = b"tiny".to_vec();
    let frame = encode_frame(&small);
    assert_eq!(frame[8], 0);
    assert_eq!(decode_frame(&frame), Some(small));
    let large = "abc ".repeat(500).into_bytes();
    let frame = encode_frame(&large);
    assert_eq!(frame[8], 1);
    assert!(frame.len() < large.len());
    assert_eq!(decode_frame(&frame).as_deref(), Some(large.as_slice()));
    let mut flipped = frame.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0xFF;
    assert_eq!(decode_frame(&flipped), None);
    assert_eq!(decode_frame(&frame[..frame.len() - 1]), None);
    assert_eq!(decode_frame(&[]), None);
}

#[test]
fn the_store_is_private_and_keeps_sessions_across_reopening() {
    let root = Root::new();
    {
        let mut store = SqliteStore::open(&root.0).unwrap();
        fill(&mut store, 1, 3);
        store
            .change(&uid(1), &SessionChange::CustomTitle(Some("deploy".into())))
            .unwrap();
        store.change(&uid(1), &SessionChange::Pinned(true)).unwrap();
        assert_eq!(mode(&root.0), 0o700);
        assert_eq!(mode(&root.0.join(INDEX_FILE)), 0o600);
        let session = store.session_dir(&uid(1));
        assert_eq!(mode(&session), 0o700);
        let segment = session.join("panes/1/seg-000001.bin");
        assert_eq!(mode(&segment), 0o600);
        assert!(fs::read(&segment).unwrap().starts_with(FILE_HEADER));
    }
    let store = SqliteStore::open(&root.0).unwrap();
    let list = store.sessions().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].display_title(), "deploy");
    assert!(list[0].pinned);
    assert_eq!(list[0].commands, 3);
    assert_eq!(list[0].state, SessionState::Open);
    let loaded = store.load(&uid(1)).unwrap().unwrap();
    assert_eq!(loaded.commands.len(), 3);
    assert_eq!(loaded.commands[2].0.text, format!("echo {MARKER} 2"));
    assert_eq!(loaded.panes[0].shell, "zsh");
    assert_eq!(store.search("DEPLOY").unwrap(), vec![uid(1)]);
    assert_eq!(store.search(&format!("{MARKER} 1")).unwrap(), vec![uid(1)]);
    assert!(store.search("100%").unwrap().is_empty());
    assert!(store.search("echo_").unwrap().is_empty());
    assert_eq!(store.load(&uid(2)).unwrap(), None);
    let mut store = store;
    assert_eq!(
        store.change(&uid(2), &SessionChange::Pinned(true)),
        Err(StoreError::UnknownSession)
    );
}

#[test]
fn deleting_a_session_leaves_zero_residue() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    fill(&mut store, 1, 40);
    fill(&mut store, 2, 2);
    let before = index_size(&root.0);
    let dir = store.session_dir(&uid(1));
    assert!(dir.is_dir());
    let report = store.delete(&[uid(1), uid(1), uid(9)]).unwrap();
    assert_eq!(report.sessions, 1);
    assert!(report.bytes_freed > 0);
    assert!(!dir.exists());
    assert_eq!(store.freelist().unwrap(), 0);
    assert_eq!(store.wal_bytes(), 0);
    assert!(index_size(&root.0) < before);
    assert_eq!(store.load(&uid(1)).unwrap(), None);
    assert_eq!(store.sessions().unwrap().len(), 1);
    assert_eq!(fs::read_dir(root.0.join(".trash")).unwrap().count(), 0);
    assert_absent(&root.0, &format!("{MARKER} title 1"));
    assert_absent(&root.0, &uid(1).to_string());
    assert!(store.load(&uid(2)).unwrap().unwrap().commands.len() == 2);
    store.delete(&[uid(2)]).unwrap();
    drop(store);
    assert_no_marker(&root.0);
}

#[test]
fn deleting_everything_leaves_an_empty_index() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    for seed in 1..=5 {
        fill(&mut store, seed, 10);
    }
    let all: Vec<SessionUid> = (1..=5).map(uid).collect();
    let report = store.delete(&all).unwrap();
    assert_eq!(report.sessions, 5);
    assert_eq!(store.usage().unwrap().sessions, 0);
    assert_eq!(fs::read_dir(root.0.join("sessions")).unwrap().count(), 0);
    assert_eq!(store.freelist().unwrap(), 0);
    assert_eq!(store.wal_bytes(), 0);
    drop(store);
    assert_no_marker(&root.0);
}

#[test]
fn an_interrupted_delete_is_finished_by_the_reconciler() {
    let root = Root::new();
    {
        let mut store = SqliteStore::open(&root.0).unwrap();
        fill(&mut store, 1, 8);
        fill(&mut store, 2, 1);
    }
    let marked = {
        let store = SqliteStore::open(&root.0).unwrap();
        store.session_dir(&uid(1))
    };
    let trash = root.0.join(".trash").join(uid(1).to_string());
    fs::rename(&marked, &trash).unwrap();
    let stray = root.0.join("sessions").join("not-a-session");
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("x.bin"), MARKER).unwrap();
    {
        let mut store = SqliteStore::open(&root.0).unwrap();
        store.reconcile().unwrap();
        let list = store.sessions().unwrap();
        assert_eq!(list.len(), 2);
        assert!(
            list.iter()
                .all(|session| session.state == SessionState::Closed)
        );
        let first = store.load(&uid(1)).unwrap().unwrap();
        assert!(first.commands.is_empty());
        assert_eq!(first.summary.bytes, 0);
        assert!(!trash.exists());
        assert!(!stray.exists());
        store.delete(&[uid(1), uid(2)]).unwrap();
        assert_eq!(store.freelist().unwrap(), 0);
        assert_eq!(store.wal_bytes(), 0);
    }
    assert_no_marker(&root.0);
}

#[test]
fn torn_and_damaged_frames_are_skipped_on_load() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    fill(&mut store, 1, 3);
    let segment = store.session_dir(&uid(1)).join("panes/1/seg-000001.bin");
    let mut bytes = fs::read(&segment).unwrap();
    let length = bytes.len();
    bytes[length - 1] ^= 0xFF;
    bytes.extend_from_slice(b"\x40\x00\x00\x00torn");
    fs::write(&segment, &bytes).unwrap();
    let loaded = store.load(&uid(1)).unwrap().unwrap();
    assert_eq!(loaded.commands.len(), 2);
    fs::write(&segment, b"XXXXjunk").unwrap();
    assert!(store.load(&uid(1)).unwrap().unwrap().commands.is_empty());
}

#[test]
fn segments_rotate_per_pane_and_trimming_drops_the_oldest() {
    let root = Root::new();
    let mut store = SqliteStore::open(&root.0).unwrap();
    store.create(&new_session(1)).unwrap();
    let noisy = encode_block(&block("cat noise", &noisy_output(7, 2_000)));
    let rounds = u32::try_from(3 * ROTATE_AT / noisy.len() as u64).unwrap() + 2;
    let mut total = 0;
    for round in 0..rounds {
        let pane = 1 + round % 2;
        total = store
            .append(&uid(1), &command(pane, &format!("cat {round}")), &noisy)
            .unwrap();
    }
    let session = store.session_dir(&uid(1));
    let mut files = Vec::new();
    files_under(&session, &mut files);
    files.sort();
    assert!(files.len() >= 4, "{files:?}");
    for file in &files {
        assert!(fs::metadata(file).unwrap().len() <= ROTATE_AT + noisy.len() as u64);
    }
    let budget = total / 2;
    let freed = store.trim(&uid(1), budget).unwrap();
    assert!(freed > 0);
    let after = store.sessions().unwrap()[0].bytes;
    assert_eq!(after, total - freed);
    assert!(after <= budget || store.trim(&uid(1), budget).unwrap() == 0);
    let loaded = store.load(&uid(1)).unwrap().unwrap();
    let texts: Vec<&str> = loaded
        .commands
        .iter()
        .map(|(command, _)| command.text.as_str())
        .collect();
    assert!(texts.contains(&format!("cat {}", rounds - 1).as_str()));
    assert!(texts.contains(&format!("cat {}", rounds - 2).as_str()));
    assert!(!texts.contains(&"cat 0"));
    assert_eq!(store.freelist().unwrap(), 0);
    assert_eq!(store.trim(&uid(1), u64::MAX).unwrap(), 0);
}

#[test]
fn the_library_records_redacted_blocks_and_enforces_limits() {
    let root = Root::new();
    let store = SqliteStore::open(&root.0).unwrap();
    let retention = Retention {
        max_session_bytes: 400_000,
        ..Retention::default()
    };
    let mut library = Library::new(store, Redactor::default(), retention);
    library.startup(10_000).unwrap();
    library.open(new_session(1)).unwrap();
    let mut tree = PaneTree::new();
    tree.split(PaneKey(1), SplitAxis::Vertical).unwrap();
    library
        .update(&uid(1), SessionChange::Layout(tree.to_layout()))
        .unwrap();
    library
        .record(
            &uid(1),
            PaneKey(1),
            block(
                "export GITHUB_TOKEN=hunter2hunter2",
                "password=swordfish\r\n",
            ),
            Some("main"),
            20_000,
        )
        .unwrap();
    for round in 0..40u64 {
        let noisy = block("cat noise", &noisy_output(round, 600));
        library
            .record(&uid(1), PaneKey(2), noisy, None, 20_001)
            .unwrap();
    }
    let usage = library.usage().unwrap();
    assert!(usage.total_bytes > 0);
    let summary = &library.list().unwrap()[0];
    assert!(summary.bytes <= 400_000 + ROTATE_AT, "{}", summary.bytes);
    let restored = library.load(&uid(1)).unwrap().unwrap();
    assert_eq!(restored.tree, tree);
    assert!(
        restored
            .history
            .iter()
            .all(|command| !command.contains("hunter2"))
    );
    library
        .set_state(&uid(1), SessionState::Closed, 30_000)
        .unwrap();
    library.delete_history().unwrap();
    drop(library);
    let mut files = Vec::new();
    files_under(&root.0, &mut files);
    for file in files {
        let bytes = fs::read(&file).unwrap();
        assert!(!contains(&bytes, b"hunter2"));
        assert!(!contains(&bytes, b"swordfish"));
    }
}

#[test]
fn purge_removes_every_path_and_reports_sizes() {
    let root = Root::new();
    {
        let mut store = SqliteStore::open(&root.0).unwrap();
        fill(&mut store, 1, 2);
    }
    let extra = root.0.with_extension("config");
    fs::create_dir_all(&extra).unwrap();
    fs::write(extra.join("settings.toml"), "theme = 1").unwrap();
    let missing = root.0.with_extension("missing");
    let report = purge(&[root.0.clone(), extra.clone(), missing]);
    assert_eq!(report.removed.len(), 2);
    assert!(report.failed.is_empty());
    assert!(report.bytes_freed() > 9);
    assert!(!root.0.exists());
    assert!(!extra.exists());
}

#[test]
fn a_continued_session_records_into_the_same_row_and_deletes_without_residue() {
    let root = Root::new();
    let mut tree = PaneTree::new();
    let right = tree.split(PaneKey(1), SplitAxis::Horizontal).unwrap();
    {
        let store = SqliteStore::open(&root.0).unwrap();
        let mut library = Library::new(store, Redactor::default(), Retention::default());
        library.startup(10_000).unwrap();
        library.open(new_session(1)).unwrap();
        library
            .update(&uid(1), SessionChange::Layout(tree.to_layout()))
            .unwrap();
        library
            .record(
                &uid(1),
                right,
                block(
                    &format!("echo {MARKER} first"),
                    &format!("{MARKER} out\r\n"),
                ),
                None,
                11_000,
            )
            .unwrap();
        library.rename(&uid(1), Some("work")).unwrap();
        library
            .set_state(&uid(1), SessionState::Closed, 12_000)
            .unwrap();
    }
    let store = SqliteStore::open(&root.0).unwrap();
    let mut library = Library::new(store, Redactor::default(), Retention::default());
    library.startup(13_000).unwrap();
    let restored = library.load(&uid(1)).unwrap().unwrap();
    assert_eq!(restored.tree, tree);
    assert_eq!(restored.summary.custom_title.as_deref(), Some("work"));
    let groups = pane_blocks(&restored.tree, restored.blocks, RESTORED_LINES);
    assert_eq!(groups.len(), 2);
    assert!(groups[0].1.is_empty());
    assert_eq!(groups[1].1[0].info.command, format!("echo {MARKER} first"));
    library
        .set_state(&uid(1), SessionState::Open, 14_000)
        .unwrap();
    let mut tracker = Tracker::resume(uid(1));
    let snapshot = Snapshot {
        title: "zsh".to_string(),
        layout: tree.to_layout(),
        panes: vec![PaneRecord {
            key: right,
            cwd: "/tmp".to_string(),
            shell: "zsh".to_string(),
            suggestions: true,
        }],
    };
    for change in tracker.changes(snapshot) {
        library.update(&uid(1), change).unwrap();
    }
    library
        .record(
            &uid(1),
            PaneKey(1),
            block(&format!("echo {MARKER} second"), "two\r\n"),
            None,
            15_000,
        )
        .unwrap();
    library
        .set_state(&uid(1), SessionState::Closed, 16_000)
        .unwrap();
    let sessions = library.list().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].commands, 2);
    assert_eq!(sessions[0].last_active_ms, 16_000);
    let again = library.load(&uid(1)).unwrap().unwrap();
    assert_eq!(again.history.len(), 2);
    assert_eq!(again.panes[0].cwd, "/tmp");
    assert_eq!(library.delete_history().unwrap().sessions, 1);
    assert_eq!(library.store().freelist().unwrap(), 0);
    assert_eq!(library.store().wal_bytes(), 0);
    drop(library);
    assert_no_marker(&root.0);
    assert_absent(&root.0, &uid(1).to_string());
}
