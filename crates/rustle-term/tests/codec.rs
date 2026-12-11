#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_core::shell::{MarkerKind, encode_marker};
use rustle_term::{Block, CodecError, Terminal, decode_block, encode_block};
use support::terminal;

const NONCE: &str = "ffeeddccbbaa99887766554433221100";

fn mark(kind: MarkerKind, payload: &str) -> Vec<u8> {
    encode_marker(NONCE, kind, payload.as_bytes())
}

fn block_from(output: &str, columns: u16) -> Block {
    let mut term: Terminal = terminal(columns, 6);
    term.set_marker_nonce(NONCE);
    term.start_shell_blocks();
    term.set_spill_limits(20, 10);
    let mut bytes = mark(MarkerKind::Ready, "zsh");
    bytes.extend(mark(MarkerKind::State, "/tmp/ñ dir"));
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    bytes.extend(b"cmd\r\n");
    bytes.extend(mark(MarkerKind::CommandStart, "printf 'hé'"));
    term.feed(&bytes);
    term.feed(output.as_bytes());
    term.feed(&mark(MarkerKind::CommandEnd, "-130"));
    term.blocks().last().cloned().unwrap()
}

fn rich() -> Block {
    let mut output = String::new();
    output.push_str("\x1b[1;31mbold red\x1b[0m \x1b[38;2;1;2;3;48;5;200mtrue\x1b[0m\r\n");
    output.push_str("\x1b[4:3;58;2;9;8;7mcurly\x1b[0m \x1b[7;9;3;2;8mmix\x1b[0m\r\n");
    output
        .push_str("\x1b]8;id=a;https://example.com/ñ\x1b\\link\x1b]8;;\x1b\\ 中文 e\u{301} 🦀\r\n");
    output.push_str(&"w".repeat(300));
    output.push_str("\r\n\x1b[42m   \x1b[0m\r\n\r\nend");
    block_from(&output, 12)
}

#[test]
fn blocks_round_trip_exactly() {
    let block = rich();
    assert_eq!(block.info.exit, Some(-130));
    assert!(block.lines.iter().any(|line| line.continues()));
    assert_eq!(
        block.lines[2].hyperlink_at(1),
        Some("https://example.com/ñ")
    );
    let bytes = encode_block(&block);
    assert_eq!(decode_block(&bytes).unwrap(), block);
}

#[test]
fn every_truncation_is_rejected_without_panicking() {
    let bytes = encode_block(&rich());
    for length in 0..bytes.len() {
        assert!(decode_block(&bytes[..length]).is_err(), "length {length}");
    }
}

#[test]
fn foreign_newer_and_padded_data_are_rejected() {
    let mut bytes = encode_block(&rich());
    assert_eq!(decode_block(b"nope"), Err(CodecError::Magic));
    bytes[4] = 2;
    assert_eq!(decode_block(&bytes), Err(CodecError::Version(2)));
    bytes[4] = 1;
    bytes.push(0);
    assert_eq!(decode_block(&bytes), Err(CodecError::Invalid("length")));
}

#[test]
fn corrupted_bytes_never_panic() {
    let original = encode_block(&rich());
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    for _ in 0..20_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let mut bytes = original.clone();
        let index = usize::try_from(state % bytes.len() as u64).unwrap();
        bytes[index] ^= u8::try_from((state >> 32) & 0xff).unwrap().max(1);
        if let Ok(block) = decode_block(&bytes) {
            assert_eq!(decode_block(&encode_block(&block)).unwrap(), block);
        }
    }
}

#[test]
fn encoding_is_far_smaller_than_cells() {
    let output: String = (0..2_000)
        .map(|n| format!("\x1b[32m{n:>6}\x1b[0m some log line text with words\r\n"))
        .collect();
    let block = block_from(&output, 80);
    assert_eq!(block.lines.len(), 2_000);
    let bytes = encode_block(&block);
    assert!(bytes.len() < 2_000 * 48, "{} bytes", bytes.len());
}

#[test]
fn masking_keeps_styles_and_drops_touched_links() {
    let mut block = rich();
    let line = &mut block.lines[2];
    let text = line.text().to_string();
    let wide = text.find('中').unwrap();
    assert!(line.mask(wide..wide + '中'.len_utf8() + '文'.len_utf8()));
    assert!(line.text().contains("**"));
    assert!(!line.text().contains('中'));
    assert_eq!(line.text().chars().count(), text.chars().count());
    assert_eq!(line.hyperlinks(), vec!["https://example.com/ñ"]);
    assert!(line.mask(0..1));
    assert!(line.hyperlinks().is_empty());
    assert!(line.text().starts_with('*'));
    assert!(!line.mask(line.text().len()..line.text().len() + 4));
    let mut other = rich();
    other.lines[2].retain_hyperlinks(|target| !target.contains("example"));
    assert_eq!(other.lines[2].hyperlink_at(1), None);
    let bytes = encode_block(&block);
    assert_eq!(decode_block(&bytes).unwrap(), block);
    assert_eq!(block.lines[2].visual_rows(80), 1);
}
