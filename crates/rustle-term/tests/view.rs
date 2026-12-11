#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_core::shell::{MarkerKind, encode_marker};
use rustle_term::{FrozenLine, LinkKind, LiveExtent, Row, Terminal, UnderlineStyle};
use support::terminal;

const NONCE: &str = "aaaabbbbccccddddeeeeffff00001111";

fn frozen(output: &str) -> Vec<FrozenLine> {
    let mut term = terminal(200, 10);
    term.set_marker_nonce(NONCE);
    term.start_shell_blocks();
    let mut bytes = encode_marker(NONCE, MarkerKind::Ready, b"zsh");
    bytes.extend(encode_marker(NONCE, MarkerKind::CommandStart, b"show"));
    bytes.extend(output.as_bytes());
    bytes.extend(encode_marker(NONCE, MarkerKind::CommandEnd, b"0"));
    term.feed(&bytes);
    term.blocks()[0].lines.clone()
}

fn texts(row: &Row) -> Vec<(u16, String, bool)> {
    row.text
        .iter()
        .map(|run| (run.column, run.text.clone(), run.bold))
        .collect()
}

#[test]
fn lines_wrap_to_any_width_without_splitting_wide_characters() {
    let lines = frozen(&format!(
        "{}\r\n\r\n{}\r\na{}\r\n",
        "x".repeat(100),
        "中".repeat(21),
        "中".repeat(20)
    ));
    assert_eq!(lines[0].visual_rows(40), 3);
    assert_eq!(lines[0].visual_rows(100), 1);
    assert_eq!(lines[1].visual_rows(40), 1);
    assert_eq!(lines[2].visual_rows(40), 2);
    assert_eq!(lines[2].visual_rows(41), 2);
    assert_eq!(lines[2].visual_rows(42), 1);
    assert_eq!(lines[3].visual_rows(40), 2);
    assert_eq!(lines[3].row_text(40, 1, 0..40), "中");
}

#[test]
fn wrapped_rows_give_their_text_by_cells() {
    let lines = frozen("hello world e\u{301}\r\n");
    let line = &lines[0];
    assert_eq!(line.visual_rows(5), 3);
    assert_eq!(line.row_text(5, 0, 0..5), "hello");
    assert_eq!(line.row_text(5, 1, 0..5), " worl");
    assert_eq!(line.row_text(5, 2, 0..5), "d e\u{301}");
    assert_eq!(line.row_text(5, 0, 1..3), "el");
}

#[test]
fn frozen_rows_keep_styles_columns_and_links() {
    let lines = frozen("\x1b[1mbold\x1b[0m plain \x1b]8;;https://a.io\x1b\\go\x1b]8;;\x1b\\\r\n");
    let term: Terminal = terminal(20, 4);
    let rows = term.frozen_rows(&lines[0], 8, 0..2, None);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        texts(&rows[0]),
        vec![(0, "bold".into(), true), (5, "pla".into(), false)]
    );
    assert_eq!(
        texts(&rows[1]),
        vec![(0, "in".into(), false), (3, "go".into(), false)]
    );
    let link = &rows[1].text[1];
    assert_ne!(link.underline, rustle_term::UnderlineStyle::None);
    assert_eq!(
        term.frozen_rows(&lines[0], 8, 1..2, None),
        rows[1..].to_vec()
    );
}

#[test]
fn live_rows_cover_history_and_the_written_screen() {
    let mut term = terminal(10, 4);
    assert_eq!(
        term.live_extent(),
        LiveExtent {
            history: 0,
            used: 1
        }
    );
    term.feed(b"1\r\n2\r\n3\r\n4\r\n5\r\n6");
    let extent = term.live_extent();
    assert_eq!(
        extent,
        LiveExtent {
            history: 2,
            used: 4
        }
    );
    let (rows, cursor) = term.live_rows(0, 6, None);
    let first: Vec<String> = rows
        .iter()
        .map(|row| row.text.iter().map(|run| run.text.as_str()).collect())
        .collect();
    assert_eq!(first, vec!["1", "2", "3", "4", "5", "6"]);
    let cursor = cursor.unwrap();
    assert_eq!((cursor.row, cursor.column), (5, 1));
    let (tail, cursor) = term.live_rows(5, 10, None);
    assert_eq!(tail.len(), 1);
    assert_eq!(cursor.unwrap().row, 0);
    assert_eq!(term.live_text(0, 0..10), ("1".to_string(), false));
    term.feed(b"\r\nabcdefghijkl");
    assert_eq!(term.live_text(6, 0..10), ("abcdefghij".to_string(), true));
    assert_eq!(term.live_text(6, 2..4), ("cd".to_string(), true));
}

#[test]
fn frozen_text_urls_are_found_hit_and_painted_when_hovered() {
    let lines = frozen(
        "see https://example.com/a_(b), and \x1b]8;;https://x.io\x1b\\label\x1b]8;;\x1b\\ or http:// end\r\n",
    );
    let line = &lines[0];
    let links = line.links();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].kind, LinkKind::Hyperlink);
    assert_eq!(links[0].target, "https://x.io");
    assert_eq!(links[1].kind, LinkKind::Url);
    assert_eq!(links[1].target, "https://example.com/a_(b)");
    assert_eq!(links[1].chars, 4..29);
    assert_eq!(line.index_at(10, 0, 4), Some(4));
    assert_eq!(line.index_at(10, 2, 8), Some(28));
    assert_eq!(line.index_at(10, 9, 0), None);
    assert_eq!(
        line.link_at(28).map(|link| link.target),
        Some("https://example.com/a_(b)".into())
    );
    assert_eq!(line.link_at(29), None);
    let term: Terminal = terminal(20, 4);
    let plain = term.frozen_rows(line, 80, 0..1, None);
    let hovered = term.frozen_rows(line, 80, 0..1, Some(links[1].chars.clone()));
    let run = |row: &Row, column: u16| {
        row.text
            .iter()
            .find(|run| run.column <= column && column < run.column + run.cells)
            .cloned()
            .unwrap()
    };
    assert_eq!(run(&plain[0], 0).underline, UnderlineStyle::None);
    assert_eq!(run(&plain[0], 10).underline, UnderlineStyle::Single);
    assert_eq!(run(&plain[0], 10).color, run(&plain[0], 0).color);
    assert_ne!(run(&hovered[0], 10).color, run(&plain[0], 10).color);
    assert_eq!(run(&hovered[0], 36).color, run(&plain[0], 36).color);
}

#[test]
fn live_links_are_found_by_row_index_and_underlined() {
    let mut term = terminal(30, 3);
    term.feed(b"one\r\ngo https://a.io/x now\r\nthree\r\nfour\r\nfive");
    assert_eq!(term.live_extent().history, 2);
    let link = term.live_link_at(1, 5).unwrap();
    assert_eq!(link.target, "https://a.io/x");
    assert_eq!((link.start, link.end), ((1, 3), (1, 16)));
    assert_eq!(term.live_link_at(1, 1), None);
    assert_eq!(term.live_link_at(9, 0), None);
    let (rows, _) = term.live_rows(1, 1, Some(&link));
    let url = rows[0].text.iter().find(|run| run.column == 3).unwrap();
    assert_eq!(url.underline, UnderlineStyle::Single);
    let (plain, _) = term.live_rows(1, 1, None);
    let before = plain[0].text.iter().find(|run| run.column == 3).unwrap();
    assert_eq!(before.underline, UnderlineStyle::Single);
    assert_ne!(before.color, url.color);
}
