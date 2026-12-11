#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_core::color::Rgba;
use rustle_term::{
    GridSize, LinkKind, Palette, ScrollTarget, SelectionKind, Side, Terminal, TerminalEvent,
    UnderlineStyle, ViewportPoint,
};

fn palette() -> Palette {
    let mut ansi = [Rgba::from_hex(0x808080); 16];
    ansi[1] = Rgba::from_hex(0xF0727A);
    Palette {
        ansi,
        foreground: Rgba::from_hex(0xE8EAED),
        background: Rgba::from_hex(0x0A0C0F),
        cursor: Rgba::from_hex(0x1597C1),
        link: Rgba::from_hex(0x3DB6E0),
    }
}

fn terminal(columns: u16, rows: u16) -> Terminal {
    let size = GridSize {
        columns,
        rows,
        cell_width: 8,
        cell_height: 16,
    };
    Terminal::new(size, palette(), 1000)
}

fn point(row: u16, column: u16) -> ViewportPoint {
    ViewportPoint { row, column }
}

#[test]
fn utf8_split_across_every_read_boundary() {
    let text = "añ€🦀é";
    for chunk in 1..=4 {
        let mut term = terminal(40, 5);
        for bytes in text.as_bytes().chunks(chunk) {
            term.feed(bytes);
        }
        assert_eq!(term.row_text(0), text, "chunk size {chunk}");
    }
}

#[test]
fn completion_read_with_trailing_partial_keeps_every_char() {
    let mut term = terminal(40, 5);
    term.feed(&[0xC3]);
    term.feed(&[0xA9, b'a', 0xC3]);
    term.feed(&[0xA9]);
    assert_eq!(term.row_text(0), "éaé");
}

#[test]
fn incomplete_tail_is_flushed_at_end_of_file() {
    let mut term = terminal(40, 5);
    term.feed(&[b'x', 0xE2, 0x82]);
    assert_eq!(term.row_text(0), "x");
    term.finish();
    assert_eq!(term.row_text(0), "x\u{FFFD}");
}

#[test]
fn device_and_cursor_queries_are_answered_in_order() {
    let mut term = terminal(40, 5);
    term.feed(b"ab\x1b[c\x1b[6n");
    let replies = String::from_utf8(term.take_replies()).unwrap();
    assert!(replies.starts_with("\x1b[?"), "{replies:?}");
    assert!(replies.ends_with("\x1b[1;3R"), "{replies:?}");
    assert!(term.take_replies().is_empty());
}

#[test]
fn color_and_size_queries_use_palette_and_overrides() {
    let mut term = terminal(40, 5);
    term.feed(b"\x1b]11;?\x07");
    let reply = String::from_utf8(term.take_replies()).unwrap();
    assert!(reply.contains("rgb:0a0a/0c0c/0f0f"), "{reply:?}");
    term.feed(b"\x1b]4;1;?\x07");
    let reply = String::from_utf8(term.take_replies()).unwrap();
    assert!(reply.contains("rgb:f0f0/7272/7a7a"), "{reply:?}");
    term.feed(b"\x1b]11;rgb:01/02/03\x07\x1b]11;?\x07");
    let reply = String::from_utf8(term.take_replies()).unwrap();
    assert!(reply.contains("rgb:0101/0202/0303"), "{reply:?}");
    assert_eq!(term.snapshot(None).background.to_hex(), "#010203");
    term.feed(b"\x1b[14t");
    let reply = String::from_utf8(term.take_replies()).unwrap();
    assert_eq!(reply, "\x1b[4;80;320t");
}

#[test]
fn titles_bell_and_osc52_copy_become_events() {
    let mut term = terminal(40, 5);
    term.feed(b"\x1b]0;hola\x07\x07\x1b]52;c;aG9sYQ==\x07");
    assert_eq!(
        term.take_events(),
        vec![
            TerminalEvent::Title("hola".into()),
            TerminalEvent::Bell,
            TerminalEvent::Copy("hola".into())
        ]
    );
    term.feed(b"\x1b]52;c;?\x07");
    assert!(
        term.take_replies().is_empty(),
        "clipboard reads stay disabled"
    );
}

#[test]
fn snapshot_groups_styles_and_isolates_wide_chars() {
    let mut term = terminal(20, 3);
    term.feed("ab\x1b[31mcd\x1b[0m 漢x\x1b[44m  \x1b[0m".as_bytes());
    let snapshot = term.snapshot(None);
    let row = &snapshot.rows[0];
    let runs: Vec<(u16, u16, &str, bool)> = row
        .text
        .iter()
        .map(|run| (run.column, run.cells, run.text.as_str(), run.wide))
        .collect();
    assert_eq!(
        runs,
        vec![
            (0, 2, "ab", false),
            (2, 2, "cd", false),
            (5, 2, "漢", true),
            (7, 1, "x", false)
        ]
    );
    assert_eq!(row.text[1].color.to_hex(), "#F0727A");
    assert_eq!(row.backgrounds.len(), 1);
    assert_eq!(
        (row.backgrounds[0].column, row.backgrounds[0].cells),
        (8, 2)
    );
    assert!(snapshot.rows[1].text.is_empty());
}

#[test]
fn inverse_dim_and_decorations() {
    let mut term = terminal(20, 3);
    term.feed(b"\x1b[7mi\x1b[0m\x1b[2md\x1b[0m\x1b[4mu \x1b[0m\x1b[9ms\x1b[0m");
    let row = &term.snapshot(None).rows[0];
    assert_eq!(row.text[0].color.to_hex(), "#0A0C0F");
    assert_eq!(row.backgrounds[0].color.to_hex(), "#E8EAED");
    assert!(row.text[1].color.luminance() < Rgba::from_hex(0xE8EAED).luminance());
    assert_eq!(row.text[2].text, "u ");
    assert_eq!(row.text[2].underline, rustle_term::UnderlineStyle::Single);
    assert!(row.text[3].strikethrough);
}

#[test]
fn cursor_shape_and_glyph() {
    let mut term = terminal(20, 3);
    term.feed(b"abc\x1b[D");
    let cursor = term.snapshot(None).cursor.unwrap();
    assert_eq!((cursor.row, cursor.column, cursor.cells), (0, 2, 1));
    assert_eq!(cursor.shape, rustle_term::CursorShape::Block);
    assert_eq!(cursor.glyph.unwrap().text, "c");
    term.feed(b"\x1b[6 q");
    assert_eq!(
        term.snapshot(None).cursor.unwrap().shape,
        rustle_term::CursorShape::Beam
    );
    term.feed(b"\x1b[?25l");
    assert!(term.snapshot(None).cursor.is_none());
}

#[test]
fn selection_kinds_and_text() {
    let mut term = terminal(20, 3);
    term.feed(b"hello world\r\nsecond");
    term.start_selection(SelectionKind::Simple, point(0, 0), Side::Left);
    term.extend_selection(point(0, 4), Side::Right);
    assert_eq!(term.selected_text().unwrap(), "hello");
    let spans = term.snapshot(None).selection;
    assert_eq!((spans[0].row, spans[0].column, spans[0].cells), (0, 0, 5));
    term.start_selection(SelectionKind::Word, point(0, 8), Side::Left);
    assert_eq!(term.selected_text().unwrap(), "world");
    term.start_selection(SelectionKind::Line, point(1, 2), Side::Left);
    assert_eq!(term.selected_text().unwrap(), "second");
    term.select_all();
    assert_eq!(term.selected_text().unwrap(), "hello world\nsecond");
    term.clear_selection();
    assert!(!term.has_selection());
}

#[test]
fn urls_and_osc8_hyperlinks() {
    let mut term = terminal(40, 3);
    term.feed(b"see (https://example.com/a_(b)). ok");
    let link = term.link_at(point(0, 10)).unwrap();
    assert_eq!(link.target, "https://example.com/a_(b)");
    assert_eq!(link.kind, LinkKind::Url);
    assert_eq!((link.start, link.end), (point(0, 5), point(0, 29)));
    assert!(term.link_at(point(0, 31)).is_none());
    term.feed(b"\r\n\x1b]8;;https://rust-lang.org\x1b\\Rust\x1b]8;;\x1b\\ lang");
    let link = term.link_at(point(1, 2)).unwrap();
    assert_eq!(link.target, "https://rust-lang.org");
    assert_eq!(link.kind, LinkKind::Hyperlink);
    assert_eq!((link.start, link.end), (point(1, 0), point(1, 3)));
}

#[test]
fn wrapped_url_spans_rows() {
    let mut term = terminal(12, 4);
    term.feed(b"https://a.io/long/path");
    let link = term.link_at(point(1, 2)).unwrap();
    assert_eq!(link.target, "https://a.io/long/path");
    assert_eq!((link.start, link.end), (point(0, 0), point(1, 9)));
}

#[test]
fn synchronized_output_is_held_until_end_or_deadline() {
    let mut term = terminal(20, 3);
    term.take_dirty();
    term.feed(b"\x1b[?2026hhidden");
    assert!(term.sync_deadline().is_some());
    assert_eq!(term.row_text(0), "");
    term.take_dirty();
    term.feed(b" more");
    assert!(!term.take_dirty());
    term.feed(b"\x1b[?2026l");
    assert!(term.take_dirty());
    assert_eq!(term.row_text(0), "hidden more");
    assert!(term.sync_deadline().is_none());
}

#[test]
fn resize_reflows_wrapped_lines() {
    let mut term = terminal(10, 4);
    term.feed(b"0123456789abcde");
    assert_eq!(term.row_text(0), "0123456789");
    assert_eq!(term.row_text(1), "abcde");
    term.resize(GridSize {
        columns: 20,
        rows: 4,
        cell_width: 8,
        cell_height: 16,
    });
    assert_eq!(term.row_text(0), "0123456789abcde");
}

#[test]
fn scrollback_and_clear_buffer() {
    let mut term = terminal(20, 4);
    for line in 0..30 {
        term.feed(format!("line {line}\r\n").as_bytes());
    }
    term.feed(b"$ prompt");
    assert!(term.snapshot(None).history_size > 0);
    term.scroll(ScrollTarget::Lines(5));
    assert_eq!(term.snapshot(None).display_offset, 5);
    term.clear_buffer();
    let snapshot = term.snapshot(None);
    assert_eq!((snapshot.history_size, snapshot.display_offset), (0, 0));
    assert_eq!(term.row_text(0), "$ prompt");
    assert_eq!(term.cursor_position(), point(0, 8));
}

#[test]
fn modes_focus_and_paste() {
    let mut term = terminal(20, 3);
    term.feed(b"\x1b[?1000h\x1b[?1006h\x1b[?2004h\x1b[?1004h\x1b[?1h\x1b[?1049h");
    let modes = term.modes();
    assert!(
        modes.mouse.click
            && modes.mouse.sgr
            && modes.bracketed_paste
            && modes.app_cursor
            && modes.alt_screen
    );
    assert_eq!(term.encode_paste("x"), b"\x1b[200~x\x1b[201~");
    assert_eq!(term.set_focused(true).unwrap(), b"\x1b[I");
    assert!(term.set_focused(true).is_none());
    assert_eq!(term.set_focused(false).unwrap(), b"\x1b[O");
    let up = term.encode_key(
        rustle_term::Key::Named(rustle_term::NamedKey::Up),
        rustle_term::Modifiers::default(),
    );
    assert_eq!(up.unwrap(), b"\x1bOA");
}

#[test]
fn zsh_prompt_sp_marker_is_overwritten_on_a_clean_line() {
    let size = GridSize {
        columns: 97,
        rows: 10,
        cell_width: 8,
        cell_height: 16,
    };
    let mut term = terminal(80, 24);
    term.resize(size);
    let mut bytes = b"\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m".to_vec();
    bytes.extend(std::iter::repeat_n(b' ', 96));
    bytes.extend_from_slice(b"\r \r");
    term.feed(&bytes);
    term.feed(b"\r\x1b[0m\x1b[27m\x1b[24m\x1b[Jkenn@host ~ % \x1b[K\x1b[?2004h");
    assert_eq!(term.row_text(0), "kenn@host ~ %");
    assert_eq!(term.row_text(1), "");
}

#[test]
fn decorations_stop_at_the_attribute_reset() {
    let mut term = terminal(30, 3);
    term.feed(b"\x1b[4msub\x1b[0m x \x1b[9mtach\x1b[0m\r\n");
    let row = &term.snapshot(None).rows[0];
    let runs: Vec<(u16, u16, &str)> = row
        .text
        .iter()
        .map(|run| (run.column, run.cells, run.text.as_str()))
        .collect();
    assert_eq!(runs, vec![(0, 3, "sub"), (4, 1, "x"), (6, 4, "tach")]);
}

#[test]
fn neutral_text_stays_readable_on_colored_backgrounds() {
    let mut ansi = [Rgba::from_hex(0x7F7F7F); 16];
    ansi[0] = Rgba::from_hex(0x101010);
    let palette = Palette {
        ansi,
        foreground: Rgba::from_hex(0x16181C),
        background: Rgba::from_hex(0xFBFBFA),
        cursor: Rgba::from_hex(0x0E7FA6),
        link: Rgba::from_hex(0x0E7FA6),
    };
    let size = GridSize {
        columns: 20,
        rows: 3,
        cell_width: 8,
        cell_height: 16,
    };
    let mut term = Terminal::new(size, palette, 100);
    term.feed(b"\x1b[30;42mA\x1b[97;41mB\x1b[34;42mC\x1b[0m");
    let colors: Vec<String> = term.snapshot(None).rows[0]
        .text
        .iter()
        .map(|run| run.color.to_hex())
        .collect();
    assert_eq!(colors, vec!["#101010", "#16181C", "#7F7F7F"]);
}

#[test]
fn box_drawing_cells_get_their_own_runs() {
    let mut term = terminal(20, 3);
    term.feed("ab│─cd█".as_bytes());
    let runs: Vec<(u16, u16, String)> = term.snapshot(None).rows[0]
        .text
        .iter()
        .map(|run| (run.column, run.cells, run.text.clone()))
        .collect();
    let expected = [
        (0, 2, "ab"),
        (2, 1, "│"),
        (3, 1, "─"),
        (4, 2, "cd"),
        (6, 1, "█"),
    ];
    assert_eq!(
        runs,
        expected.map(|(column, cells, text)| (column, cells, text.to_string()))
    );
}

fn link_runs(
    term: &mut Terminal,
    row: usize,
    hover: Option<ViewportPoint>,
) -> Vec<(u16, String, bool, String)> {
    term.snapshot(hover).rows[row]
        .text
        .iter()
        .map(|run| {
            (
                run.column,
                run.text.clone(),
                run.underline == UnderlineStyle::Single,
                run.color.to_hex(),
            )
        })
        .collect()
}

#[test]
fn visible_urls_are_underlined_in_their_text_color() {
    let mut term = terminal(40, 3);
    term.feed(b"ver https://a.io/x. y\r\n");
    let row = &term.snapshot(None).rows[0];
    let url = row
        .text
        .iter()
        .find(|run| run.text == "https://a.io/x")
        .unwrap();
    assert_eq!(url.underline_color, url.color);
    let runs: Vec<(u16, String, bool)> = link_runs(&mut term, 0, None)
        .into_iter()
        .map(|(column, text, underlined, _)| (column, text, underlined))
        .collect();
    assert_eq!(
        runs,
        vec![
            (0, "ver".into(), false),
            (4, "https://a.io/x".into(), true),
            (18, ". y".into(), false)
        ]
    );
}

#[test]
fn hovered_link_takes_the_link_color() {
    let mut term = terminal(40, 3);
    term.feed(b"ver https://a.io/x. y\r\n");
    let runs = link_runs(&mut term, 0, Some(point(0, 6)));
    assert_eq!(runs[0].3, "#E8EAED");
    assert_eq!(
        (runs[1].1.as_str(), runs[1].2, runs[1].3.as_str()),
        ("https://a.io/x", true, "#3DB6E0")
    );
    let away = link_runs(&mut term, 0, Some(point(0, 1)));
    assert_eq!(away[1].3, "#E8EAED");
}

#[test]
fn osc8_hyperlinks_are_underlined_across_spaces() {
    let mut term = terminal(40, 3);
    term.feed(b"\x1b]8;;https://a.io\x1b\\dos palabras\x1b]8;;\x1b\\ fin\r\n");
    let runs: Vec<(u16, String, bool)> = link_runs(&mut term, 0, None)
        .into_iter()
        .map(|(column, text, underlined, _)| (column, text, underlined))
        .collect();
    assert_eq!(
        runs,
        vec![(0, "dos palabras".into(), true), (13, "fin".into(), false)]
    );
}

#[test]
fn wrapped_url_is_underlined_on_every_row() {
    let mut term = terminal(20, 4);
    term.feed(b"https://example.com/abcdefghij\r\n");
    let first = link_runs(&mut term, 0, None);
    let second = link_runs(&mut term, 1, None);
    assert_eq!(
        (first[0].1.as_str(), first[0].2),
        ("https://example.com/", true)
    );
    assert_eq!((second[0].1.as_str(), second[0].2), ("abcdefghij", true));
}
