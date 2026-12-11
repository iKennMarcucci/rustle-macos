#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_editor::{Buffer, Motion, Selection, byte_to_utf16, utf16_to_byte};

fn typed(text: &str) -> Buffer {
    let mut buffer = Buffer::new();
    for character in text.chars() {
        buffer.insert(&character.to_string());
    }
    buffer
}

fn at(text: &str, offset: usize) -> Buffer {
    let mut buffer = Buffer::new();
    buffer.insert(text);
    buffer.set_cursor(offset, false);
    buffer
}

#[test]
fn typing_groups_words_for_undo_and_redo_restores_them() {
    let mut buffer = typed("git commit");
    assert_eq!(buffer.text(), "git commit");
    assert_eq!(buffer.cursor(), 10);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "git");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "");
    assert!(!buffer.undo());
    assert!(buffer.redo());
    assert!(buffer.redo());
    assert_eq!(buffer.text(), "git commit");
    assert!(!buffer.redo());
    buffer.move_to(Motion::Left, false);
    buffer.insert("x");
    buffer.insert("y");
    assert_eq!(buffer.text(), "git commixyt");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "git commit");
    assert_eq!(buffer.cursor(), 9);
}

#[test]
fn deletes_group_and_cover_words_and_line_starts() {
    let mut buffer = typed("echo hello world");
    buffer.delete(Motion::Left);
    buffer.delete(Motion::Left);
    assert_eq!(buffer.text(), "echo hello wor");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "echo hello world");
    buffer.delete(Motion::WordLeft);
    assert_eq!(buffer.text(), "echo hello ");
    buffer.delete(Motion::WordLeft);
    assert_eq!(buffer.text(), "echo ");
    buffer.insert("a\nsecond line");
    buffer.delete(Motion::LineStart);
    assert_eq!(buffer.text(), "echo a\n");
    buffer.move_to(Motion::Start, false);
    buffer.delete(Motion::Right);
    buffer.delete(Motion::Right);
    assert_eq!(buffer.text(), "ho a\n");
    buffer.delete(Motion::LineEnd);
    assert_eq!(buffer.text(), "\n");
}

#[test]
fn motions_step_over_whole_graphemes() {
    let text = "a🇨🇴e\u{301}漢";
    let mut buffer = at(text, 0);
    let mut stops = vec![buffer.cursor()];
    for _ in 0..5 {
        buffer.move_to(Motion::Right, false);
        stops.push(buffer.cursor());
    }
    assert_eq!(stops, vec![0, 1, 9, 12, 15, 15]);
    buffer.delete(Motion::Left);
    buffer.delete(Motion::Left);
    assert_eq!(buffer.text(), "a🇨🇴");
    buffer.set_cursor(5, false);
    assert_eq!(buffer.cursor(), 1);
}

#[test]
fn word_motions_skip_separators_then_words() {
    let text = "git commit -m 'fix bug'";
    let mut buffer = at(text, text.len());
    let mut stops = Vec::new();
    for _ in 0..5 {
        buffer.move_to(Motion::WordLeft, false);
        stops.push(buffer.cursor());
    }
    assert_eq!(stops, vec![19, 15, 12, 4, 0]);
    let mut stops = Vec::new();
    for _ in 0..5 {
        buffer.move_to(Motion::WordRight, false);
        stops.push(buffer.cursor());
    }
    assert_eq!(stops, vec![3, 10, 13, 18, 22]);
}

#[test]
fn vertical_motion_keeps_the_display_column() {
    let text = "漢字abc\nab\n漢字漢字x";
    let mut buffer = at(text, 8);
    assert_eq!(buffer.position(buffer.cursor()), (0, 6));
    buffer.move_to(Motion::Down, false);
    assert_eq!(buffer.position(buffer.cursor()), (1, 2));
    buffer.move_to(Motion::Down, false);
    assert_eq!(buffer.position(buffer.cursor()), (2, 6));
    buffer.move_to(Motion::Up, false);
    buffer.move_to(Motion::Up, false);
    assert_eq!(buffer.cursor(), 8);
    buffer.move_to(Motion::Up, false);
    assert_eq!(buffer.cursor(), 0);
    buffer.move_to(Motion::End, false);
    buffer.move_to(Motion::Down, false);
    assert_eq!(buffer.cursor(), text.len());
    assert_eq!(buffer.offset_at(2, 5), buffer.offset_at(2, 4));
    assert_eq!(buffer.offset_at(9, 1), "漢字abc\nab\n".len());
    assert_eq!(buffer.offset_at(9, 2), "漢字abc\nab\n".len() + 3);
    assert_eq!(buffer.offset_at(1, 50), "漢字abc\nab".len());
    assert!(!buffer.on_first_line());
    assert!(buffer.on_last_line());
}

#[test]
fn selections_extend_collapse_and_get_replaced() {
    let mut buffer = at("one two three", 4);
    buffer.move_to(Motion::WordRight, true);
    assert_eq!(buffer.selected_text(), "two");
    buffer.move_to(Motion::Left, false);
    assert_eq!(buffer.selection(), Selection::cursor(4));
    buffer.move_to(Motion::LineEnd, true);
    buffer.move_to(Motion::Right, false);
    assert_eq!(buffer.cursor(), 13);
    buffer.select_all();
    assert_eq!(buffer.selected_text(), "one two three");
    buffer.insert("ls");
    assert_eq!(buffer.text(), "ls");
    buffer.select_all();
    buffer.delete(Motion::Left);
    assert!(buffer.is_empty());
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "ls");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "one two three");
}

#[test]
fn word_and_line_selection_follow_clicks() {
    let mut buffer = at("cd ~/src/rust_term\nls -la", 0);
    buffer.select_word_at(10);
    assert_eq!(buffer.selected_text(), "rust_term");
    buffer.select_word_at(4);
    assert_eq!(buffer.selected_text(), "/");
    buffer.select_word_at(buffer.text().len());
    assert_eq!(buffer.selected_text(), "la");
    buffer.select_line_at(21);
    assert_eq!(buffer.selected_text(), "ls -la");
    buffer.select_line_at(2);
    assert_eq!(buffer.selected_text(), "cd ~/src/rust_term");
}

#[test]
fn input_method_composition_is_one_undo_step() {
    let mut buffer = typed("echo ");
    buffer.set_marked("に", None);
    assert_eq!(buffer.marked(), Some(5..8));
    buffer.set_marked("にほ", Some(3..6));
    assert_eq!(buffer.text(), "echo にほ");
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 8,
            head: 11
        }
    );
    buffer.insert("日本");
    assert_eq!(buffer.text(), "echo 日本");
    assert_eq!(buffer.marked(), None);
    assert_eq!(buffer.cursor(), 11);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "echo ");
    buffer.set_marked("´", None);
    buffer.unmark();
    assert_eq!(buffer.text(), "echo ´");
    buffer.set_marked("x", None);
    buffer.set_marked("", None);
    assert_eq!(buffer.text(), "echo ´");
    assert_eq!(buffer.marked(), None);
}

#[test]
fn replacing_ranges_snaps_to_characters() {
    let mut buffer = at("cafe", 4);
    buffer.replace(3..4, "é");
    assert_eq!(buffer.text(), "café");
    assert_eq!(buffer.cursor(), 5);
    buffer.replace(4..99, "e");
    assert_eq!(buffer.text(), "cafe");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "café");
}

#[test]
fn utf16_offsets_convert_both_ways() {
    let text = "a🦀ñ";
    assert_eq!(byte_to_utf16(text, 0), 0);
    assert_eq!(byte_to_utf16(text, 1), 1);
    assert_eq!(byte_to_utf16(text, 5), 3);
    assert_eq!(byte_to_utf16(text, 3), 1);
    assert_eq!(byte_to_utf16(text, 99), 4);
    assert_eq!(utf16_to_byte(text, 3), 5);
    assert_eq!(utf16_to_byte(text, 2), 1);
    assert_eq!(utf16_to_byte(text, 9), 7);
}

#[test]
fn replacing_or_taking_the_text_forgets_undo() {
    let mut buffer = typed("ls");
    buffer.set_text("git status\ngit diff");
    assert_eq!(buffer.cursor(), buffer.text().len());
    assert!(!buffer.undo());
    assert_eq!(buffer.take(), "git status\ngit diff");
    assert!(buffer.is_empty());
    assert!(!buffer.undo());
}
