#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_core::shell::{MarkerKind, ShellMarker, encode_marker};
use rustle_term::Terminal;
use support::terminal;

const NONCE: &str = "0123456789abcdef0123456789abcdef";

fn marker(kind: MarkerKind, payload: &str) -> Vec<u8> {
    encode_marker(NONCE, kind, payload.as_bytes())
}

fn expected(kind: MarkerKind, payload: &str) -> ShellMarker {
    ShellMarker {
        kind,
        payload: payload.as_bytes().to_vec(),
    }
}

fn marked_terminal() -> Terminal {
    let mut term = terminal(20, 4);
    term.set_marker_nonce(NONCE);
    term
}

fn stream() -> Vec<u8> {
    let mut bytes = b"a\xc3\xb1".to_vec();
    bytes.extend(marker(MarkerKind::CommandStart, "echo \u{1b}[1m; \u{7} ñ"));
    bytes.extend("b€\r\n".as_bytes());
    bytes.extend(marker(MarkerKind::CommandEnd, "0"));
    bytes.extend(b"\x1b[1mc\x1b[0m");
    bytes.extend(marker(MarkerKind::State, "/tmp/a b"));
    bytes.extend("🦀".as_bytes());
    bytes
}

#[test]
fn markers_are_invisible_and_reported_in_order() {
    let mut term = marked_terminal();
    term.feed(&stream());
    assert_eq!(term.row_text(0), "añb€");
    assert_eq!(term.row_text(1), "c🦀");
    assert_eq!(
        term.take_markers(),
        vec![
            expected(MarkerKind::CommandStart, "echo \u{1b}[1m; \u{7} ñ"),
            expected(MarkerKind::CommandEnd, "0"),
            expected(MarkerKind::State, "/tmp/a b"),
        ]
    );
    assert!(term.take_markers().is_empty());
    assert_eq!(term.foreign_markers(), 0);
}

#[test]
fn every_split_point_yields_the_same_markers_and_text() {
    let bytes = stream();
    let mut whole = marked_terminal();
    whole.feed(&bytes);
    let markers = whole.take_markers();
    for split in 0..=bytes.len() {
        let mut term = marked_terminal();
        term.feed(&bytes[..split]);
        let mut seen = term.take_markers();
        term.feed(&bytes[split..]);
        seen.extend(term.take_markers());
        assert_eq!(seen, markers, "split at {split}");
        assert_eq!(term.row_text(0), whole.row_text(0), "split at {split}");
        assert_eq!(term.row_text(1), whole.row_text(1), "split at {split}");
    }
}

#[test]
fn byte_by_byte_feed_matches() {
    let bytes = stream();
    let mut term = marked_terminal();
    let mut seen = Vec::new();
    for byte in &bytes {
        term.feed(std::slice::from_ref(byte));
        seen.extend(term.take_markers());
    }
    assert_eq!(seen.len(), 3);
    assert_eq!(term.row_text(1), "c🦀");
}

#[test]
fn wrong_nonce_and_malformed_markers_are_ignored_and_counted() {
    let mut term = marked_terminal();
    term.feed(&encode_marker("ffff", MarkerKind::CommandEnd, b"0"));
    term.feed(b"\x1b]7777;0123456789abcdef0123456789abcdef;D;3\x07");
    term.feed(b"\x1b]7777;0123456789abcdef0123456789abcdef;Z;30\x07");
    term.feed(b"\x1b]7777\x07\x1b]133;A\x07x");
    assert!(term.take_markers().is_empty());
    assert_eq!(term.foreign_markers(), 3);
    assert_eq!(term.row_text(0), "x");
}

#[test]
fn string_terminator_ends_a_marker_too() {
    let mut term = marked_terminal();
    let mut bytes = marker(MarkerKind::EditorReady, "");
    bytes.pop();
    bytes.extend(b"\x1b\\ok");
    term.feed(&bytes);
    assert_eq!(
        term.take_markers(),
        vec![expected(MarkerKind::EditorReady, "")]
    );
    assert_eq!(term.row_text(0), "ok");
}

#[test]
fn without_a_nonce_markers_are_invisible_and_not_reported() {
    let mut term = terminal(20, 4);
    term.feed(&stream());
    assert!(term.take_markers().is_empty());
    assert_eq!(term.row_text(0), "añb€");
    assert_eq!(term.foreign_markers(), 0);
}
