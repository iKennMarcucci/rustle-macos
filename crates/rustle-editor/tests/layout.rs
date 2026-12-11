use rustle_editor::{Layout, TAB_CELLS, cells, width};

fn rows(text: &str, columns: u16) -> Vec<&str> {
    Layout::new(text, columns)
        .rows()
        .iter()
        .map(|range| &text[range.clone()])
        .collect()
}

#[test]
fn rows_wrap_at_the_width_and_break_at_newlines() {
    assert_eq!(rows("", 4), vec![""]);
    assert_eq!(rows("abc", 4), vec!["abc"]);
    assert_eq!(rows("abcdefg", 4), vec!["abcd", "efg"]);
    assert_eq!(rows("abcdefgh", 4), vec!["abcd", "efgh", ""]);
    assert_eq!(rows("ab\n\ncd\n", 4), vec!["ab", "", "cd", ""]);
    assert_eq!(rows("abcd\nx", 4), vec!["abcd", "", "x"]);
    assert_eq!(rows("abc", 0), vec!["a", "b", "c", ""]);
}

#[test]
fn wide_graphemes_and_tabs_never_split() {
    assert_eq!(rows("a日本", 4), vec!["a日", "本"]);
    assert_eq!(rows("日本語", 4), vec!["日本", "語"]);
    assert_eq!(rows("\tx", 4), vec!["\t", "x"]);
    assert_eq!(rows("e\u{301}🦀x", 3), vec!["e\u{301}🦀", "x"]);
    assert_eq!(cells("\t"), TAB_CELLS);
    assert_eq!(width("a日\t"), 3 + TAB_CELLS);
}

#[test]
fn carets_sit_on_the_row_that_draws_them() {
    let text = "abcdefgh";
    let layout = Layout::new(text, 4);
    assert_eq!(layout.locate(text, 0), (0, 0));
    assert_eq!(layout.locate(text, 3), (0, 3));
    assert_eq!(layout.locate(text, 4), (1, 0));
    assert_eq!(layout.locate(text, 8), (2, 0));
    assert_eq!(layout.locate(text, 99), (2, 0));
    let text = "ab\n\n日x";
    let layout = Layout::new(text, 4);
    assert_eq!(layout.locate(text, 2), (0, 2));
    assert_eq!(layout.locate(text, 3), (1, 0));
    assert_eq!(layout.locate(text, 4), (2, 0));
    assert_eq!(layout.locate(text, 7), (2, 2));
    assert_eq!(layout.locate(text, 8), (2, 3));
}

#[test]
fn clicks_map_cells_back_to_offsets() {
    let text = "abcdefg\n日本";
    let layout = Layout::new(text, 4);
    assert_eq!(layout.offset_at(text, 0, 0), 0);
    assert_eq!(layout.offset_at(text, 0, 2), 2);
    assert_eq!(layout.offset_at(text, 0, 9), 3);
    assert_eq!(layout.offset_at(text, 1, 9), 7);
    assert_eq!(layout.offset_at(text, 2, 1), 8);
    assert_eq!(layout.offset_at(text, 2, 2), 11);
    assert_eq!(layout.offset_at(text, 2, 3), 11);
    assert_eq!(layout.offset_at(text, 9, 9), 14);
    let text = "abcd";
    let layout = Layout::new(text, 4);
    assert_eq!(layout.offset_at(text, 0, 9), 4);
    assert_eq!(layout.offset_at(text, 1, 0), 4);
}
