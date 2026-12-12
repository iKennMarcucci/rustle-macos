#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use rustle_core::shell::{MarkerKind, encode_marker};
use rustle_term::{Block, BlockKind, FrozenLine, Phase, Terminal, decode_block, encode_block};
use support::{grid, palette, terminal};

const NONCE: &str = "00112233445566778899aabbccddeeff";

fn mark(kind: MarkerKind, payload: &str) -> Vec<u8> {
    encode_marker(NONCE, kind, payload.as_bytes())
}

fn blocks_terminal(columns: u16, rows: u16) -> Terminal {
    let mut term = terminal(columns, rows);
    term.set_marker_nonce(NONCE);
    term.start_shell_blocks();
    term
}

fn started(columns: u16, rows: u16) -> Terminal {
    let mut term = blocks_terminal(columns, rows);
    let mut bytes = mark(MarkerKind::Ready, "zsh 5.9");
    bytes.extend(mark(MarkerKind::State, "/h"));
    bytes.extend(b"\r");
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    term.feed(&bytes);
    term
}

fn launch(text: &str, output: &str) -> Vec<u8> {
    let mut bytes = format!("{text}\r\n").into_bytes();
    bytes.extend(mark(MarkerKind::CommandStart, text));
    bytes.extend(output.as_bytes());
    bytes
}

fn command(text: &str, output: &str, exit: &str) -> Vec<u8> {
    let mut bytes = launch(text, output);
    if !exit.is_empty() {
        bytes.extend(mark(MarkerKind::CommandEnd, exit));
    }
    bytes.extend(mark(MarkerKind::State, "/h"));
    bytes.extend(b"\r");
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    bytes
}

fn texts(block: &Block) -> Vec<&str> {
    block.lines.iter().map(|line| line.text()).collect()
}

fn summary(term: &Terminal) -> Vec<(BlockKind, String, Option<i32>, Vec<String>)> {
    term.blocks()
        .iter()
        .map(|block| {
            (
                block.info.kind,
                block.info.command.clone(),
                block.info.exit,
                block
                    .lines
                    .iter()
                    .map(|line| line.text().to_string())
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn startup_output_before_ready_becomes_a_background_block() {
    let mut term = blocks_terminal(40, 6);
    assert_eq!(term.phase(), Some(Phase::Starting));
    term.feed(b"Last login: today\r\nwelcome\r\n");
    term.feed(&mark(MarkerKind::Ready, "zsh 5.9"));
    term.feed(&mark(MarkerKind::State, "/home/a"));
    assert_eq!(term.phase(), Some(Phase::Idle));
    assert_eq!(term.cwd(), "/home/a");
    let blocks = term.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].info.kind, BlockKind::Background);
    assert_eq!(texts(&blocks[0]), vec!["Last login: today", "welcome"]);
    assert!(term.live_lines().is_empty());
    term.feed(&mark(MarkerKind::EditorReady, ""));
    assert!(term.editing());
}

#[test]
fn a_command_becomes_a_block_with_its_output_exit_and_cwd() {
    let mut term = started(40, 6);
    let revision = term.blocks_revision();
    term.feed(&command("ls -l", "a\r\nb\r\n", "0"));
    assert!(term.blocks_revision() > revision);
    let blocks = term.blocks();
    assert_eq!(blocks.len(), 1);
    let block = &blocks[0];
    assert_eq!(block.info.kind, BlockKind::Command);
    assert_eq!(block.info.command, "ls -l");
    assert_eq!(block.info.exit, Some(0));
    assert_eq!(block.info.cwd, "/h");
    assert!(block.info.duration.is_some());
    assert_eq!(texts(block), vec!["a", "b"]);
    assert!(term.editing());
    term.feed(b"next");
    assert_eq!(term.row_text(0), "next");
}

#[test]
fn running_block_is_live_until_it_ends() {
    let mut term = started(40, 6);
    term.feed(&launch("make", "compiling\r\n"));
    assert_eq!(term.phase(), Some(Phase::Running));
    let (info, spilled) = term.running_block().unwrap();
    assert_eq!(info.command, "make");
    assert!(spilled.is_empty());
    assert!(term.blocks().is_empty());
}

#[test]
fn missing_markers_still_close_blocks() {
    let mut term = started(40, 6);
    let mut bytes = command("one", "1\r\n", "");
    bytes.extend(mark(MarkerKind::CommandStart, "two"));
    bytes.extend(b"2\r\n");
    bytes.extend(mark(MarkerKind::CommandEnd, "3"));
    bytes.extend(mark(MarkerKind::CommandEnd, "4"));
    term.feed(&bytes);
    assert_eq!(
        summary(&term),
        vec![
            (BlockKind::Command, "one".into(), None, vec!["1".into()]),
            (BlockKind::Command, "two".into(), Some(3), vec!["2".into()]),
        ]
    );
}

#[test]
fn background_output_above_the_prompt_becomes_its_own_block() {
    let mut term = started(40, 6);
    let mut bytes = command("sleep 1 &", "[1] 42\r\n", "0");
    bytes.extend(mark(MarkerKind::CommandStart, "true"));
    bytes.extend(mark(MarkerKind::CommandEnd, "0"));
    bytes.extend(b"[1]  + done       sleep 1\r\n");
    bytes.extend(mark(MarkerKind::State, "/h"));
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    bytes.extend(b"echo");
    term.feed(&bytes);
    let summary = summary(&term);
    assert_eq!(summary.len(), 3);
    assert_eq!(summary[1].3, Vec::<String>::new());
    assert_eq!(
        summary[2],
        (
            BlockKind::Background,
            String::new(),
            None,
            vec!["[1]  + done       sleep 1".into()]
        )
    );
    assert_eq!(term.row_text(0), "echo");
    assert_eq!(term.cursor_position().row, 0);
}

#[test]
fn output_that_lands_in_the_input_area_is_kept_apart_from_the_command() {
    let mut term = started(20, 6);
    let mut bytes =
        b"ecbg-done\r\n[1]  + done  job\r\n\r\nho hi wrapping past the edge\r\n".to_vec();
    bytes.extend(mark(
        MarkerKind::CommandStart,
        "echo hi wrapping past the edge",
    ));
    bytes.extend(b"hi\r\n");
    bytes.extend(mark(MarkerKind::CommandEnd, "0"));
    term.feed(&bytes);
    assert_eq!(
        summary(&term),
        vec![
            (
                BlockKind::Background,
                String::new(),
                None,
                vec!["ecbg-done".into(), "[1]  + done  job".into()]
            ),
            (
                BlockKind::Command,
                "echo hi wrapping past the edge".into(),
                Some(0),
                vec!["hi".into()]
            ),
        ]
    );
}

#[test]
fn a_prompt_prefixed_or_multi_line_echo_is_not_background_output() {
    let mut term = started(40, 6);
    let mut bytes = b"\xe2\x9d\xaf for i in 1 2; do\r\necho $i\r\ndone\r\n".to_vec();
    bytes.extend(mark(
        MarkerKind::CommandStart,
        "for i in 1 2; do echo $i; done",
    ));
    bytes.extend(b"1\r\n2\r\n");
    bytes.extend(mark(MarkerKind::CommandEnd, "0"));
    term.feed(&bytes);
    assert_eq!(term.blocks().len(), 1);
    assert_eq!(texts(&term.blocks()[0]), vec!["1", "2"]);
}

#[test]
fn a_command_reported_after_it_ran_takes_the_output_below_its_echo() {
    let mut term = started(40, 6);
    term.set_spill_limits(20, 10);
    let output: String = (1..=50).map(|n| format!("{n}\r\n")).collect();
    let mut bytes = format!("(seq 1 50)\r\n{output}x").into_bytes();
    bytes.extend(mark(MarkerKind::LateStart, "(seq 1 50)"));
    bytes.extend(mark(MarkerKind::CommandEnd, "0"));
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    term.feed(&bytes);
    let mut expected: Vec<String> = (1..=50).map(|n| n.to_string()).collect();
    expected.push("x".into());
    assert_eq!(
        summary(&term),
        vec![(BlockKind::Command, "(seq 1 50)".into(), Some(0), expected)]
    );
}

#[test]
fn empty_enters_at_the_prompt_do_not_push_the_input_down() {
    let mut term = started(40, 6);
    let mut bytes = Vec::new();
    for _ in 0..3 {
        bytes.extend(b"\r\n");
        bytes.extend(mark(MarkerKind::EditorReady, ""));
    }
    bytes.extend(b"typed");
    term.feed(&bytes);
    assert_eq!(term.cursor_position().row, 0);
    assert_eq!(term.row_text(0), "typed");
    assert!(term.blocks().is_empty());
}

#[test]
fn clear_removes_blocks_and_its_own_block() {
    let mut term = started(40, 6);
    term.feed(&command("echo a", "a\r\n", "0"));
    term.feed(&command("echo b", "b\r\n", "0"));
    assert_eq!(term.blocks().len(), 2);
    let mut bytes = b"clear\r\n".to_vec();
    bytes.extend(mark(MarkerKind::CommandStart, "clear"));
    bytes.extend(mark(MarkerKind::Clear, ""));
    bytes.extend(b"\x1b[H\x1b[2J\x1b[3J");
    bytes.extend(mark(MarkerKind::CommandEnd, "0"));
    term.feed(&bytes);
    assert!(term.blocks().is_empty());
    term.feed(&command("echo c", "c\r\n", "0"));
    assert_eq!(term.blocks().len(), 1);
    term.clear_buffer();
    assert!(term.blocks().is_empty());
}

#[test]
fn a_program_ending_in_the_alternate_screen_leaves_its_modes() {
    let mut term = started(40, 6);
    term.feed(&command(
        "vim",
        "before\r\n\x1b[?1049h\x1b[?1000h\x1b[?1006h\x1b[?25lALT SCREEN",
        "0",
    ));
    assert_eq!(
        summary(&term),
        vec![(
            BlockKind::Command,
            "vim".into(),
            Some(0),
            vec!["before".into()]
        )]
    );
    let modes = term.modes();
    assert!(!modes.alt_screen && !modes.mouse.click && !modes.mouse.sgr);
}

#[test]
fn synchronized_output_is_flushed_before_the_block_ends() {
    let mut term = started(40, 6);
    term.feed(&command("tui", "\x1b[?2026hinside\r\n", "0"));
    assert_eq!(texts(&term.blocks()[0]), vec!["inside"]);
}

#[test]
fn soft_wrapped_output_is_one_logical_line() {
    let mut term = started(40, 6);
    let long = "x".repeat(100);
    term.feed(&command("long", &format!("{long}\r\nend\r\n"), "0"));
    assert_eq!(texts(&term.blocks()[0]), vec![long.as_str(), "end"]);
}

#[test]
fn styles_links_wide_and_combining_characters_survive_freezing() {
    let mut term = started(40, 6);
    term.feed(&command(
        "show",
        "\x1b]8;;https://a.io\x1b\\link\x1b]8;;\x1b\\ \x1b[31m中文\x1b[0m e\u{301}\r\n",
        "0",
    ));
    let line = &term.blocks()[0].lines[0];
    assert_eq!(line.text(), "link 中文 e\u{301}");
    assert_eq!(line.hyperlink_at(0), Some("https://a.io"));
    assert_eq!(line.hyperlink_at(3), Some("https://a.io"));
    assert_eq!(line.hyperlink_at(4), None);
}

#[test]
fn spilled_history_keeps_every_line_in_order() {
    let mut term = started(20, 5);
    term.set_spill_limits(40, 20);
    let output: String = (1..=1000).map(|n| format!("{n}\r\n")).collect();
    term.feed(&launch("seq 1 1000", &output));
    let (_, spilled) = term.running_block().unwrap();
    assert!(!spilled.is_empty());
    assert!(term.live_lines().len() <= 45);
    term.feed(&mark(MarkerKind::CommandEnd, "0"));
    let lines = texts(&term.blocks()[0]);
    let expected: Vec<String> = (1..=1000).map(|n| n.to_string()).collect();
    assert_eq!(lines, expected);
}

#[test]
fn a_logical_line_longer_than_history_is_cut_and_marked() {
    let mut term = started(10, 4);
    term.set_spill_limits(20, 10);
    let long = "y".repeat(500);
    term.feed(&launch("long", &format!("{long}\r\n")));
    term.feed(&mark(MarkerKind::CommandEnd, "0"));
    let block = &term.blocks()[0];
    let joined: String = block.lines.iter().map(|line| line.text()).collect();
    assert_eq!(joined, long);
    assert!(block.lines.len() > 1);
    assert!(
        block.lines[..block.lines.len() - 1]
            .iter()
            .all(|line| line.continues())
    );
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> usize {
        usize::try_from(self.next() % limit).unwrap()
    }
}

fn session() -> Vec<u8> {
    let mut bytes = b"motd\r\n".to_vec();
    bytes.extend(mark(MarkerKind::Ready, "zsh"));
    bytes.extend(mark(MarkerKind::State, "/h"));
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    bytes.extend(command("echo ñ", "ñ 中 😀\r\n", "0"));
    bytes.extend(command("false", "", "1"));
    let many: String = (0..300).map(|n| format!("line {n} é\r\n")).collect();
    bytes.extend(command("seq", &many, "0"));
    bytes.extend(command("bar", "\r10%\r50%\r100%\r\n", "0"));
    bytes.extend(command("noeol", "tail", "0"));
    bytes
}

#[test]
fn random_read_sizes_give_the_same_blocks() {
    let bytes = session();
    let mut whole = blocks_terminal(30, 8);
    whole.set_spill_limits(40, 20);
    whole.feed(&bytes);
    let expected = summary(&whole);
    assert_eq!(expected.len(), 6);
    assert_eq!(expected[4].3, vec!["100%".to_string()]);
    assert_eq!(expected[5].3, vec!["tail".to_string()]);
    for seed in 1..=20 {
        let mut rng = Rng(seed * 7919);
        let mut term = blocks_terminal(30, 8);
        term.set_spill_limits(40, 20);
        let mut index = 0;
        while index < bytes.len() {
            let size = (1 + rng.below(64)).min(bytes.len() - index);
            term.feed(&bytes[index..index + size]);
            index += size;
        }
        assert_eq!(summary(&term), expected, "seed {seed}");
    }
}

#[test]
fn process_blocks_end_with_the_program() {
    let mut term = terminal(40, 6);
    term.start_process_block("ssh host", "/");
    assert_eq!(term.phase(), Some(Phase::Running));
    term.feed(b"Welcome\r\nbye\r\n");
    term.finish();
    term.process_exited(255);
    assert_eq!(
        summary(&term),
        vec![(
            BlockKind::Process,
            "ssh host".into(),
            Some(255),
            vec!["Welcome".into(), "bye".into()]
        )]
    );
}

#[test]
fn process_blocks_follow_one_another_with_a_clean_terminal() {
    let mut term = terminal(40, 6);
    assert!(term.begin_process_block("1/2 · make", "/tmp"));
    assert!(!term.begin_process_block("too early", "/tmp"));
    term.feed(b"kept\r\n\x1b[?1049h\x1b[?1000h\x1b[?2004hfull screen\x1b]0;app\x07\x1b[1;31m");
    term.finish();
    term.process_exited(1);
    assert!(term.begin_process_block("2/2 · test", "/srv"));
    assert_eq!(term.phase(), Some(Phase::Running));
    assert_eq!(term.cwd(), "/srv");
    let modes = term.modes();
    assert!(!modes.alt_screen && !modes.bracketed_paste);
    assert_eq!(modes.mouse, Default::default());
    term.feed(b"plain\r\n");
    term.finish();
    term.process_exited(0);
    assert_eq!(
        summary(&term),
        vec![
            (
                BlockKind::Process,
                "1/2 · make".into(),
                Some(1),
                vec!["kept".into()]
            ),
            (
                BlockKind::Process,
                "2/2 · test".into(),
                Some(0),
                vec!["plain".into()]
            ),
        ]
    );
    assert!(term.take_replies().is_empty());
}

fn joined(lines: impl Iterator<Item = (String, bool)>) -> Vec<String> {
    let mut out = Vec::new();
    let mut open = String::new();
    for (text, continues) in lines {
        open.push_str(&text);
        if !continues {
            out.push(std::mem::take(&mut open));
        }
    }
    if !open.is_empty() {
        out.push(open);
    }
    out
}

fn random_text(rng: &mut Rng) -> String {
    const PIECES: [&str; 8] = ["a", "b c", "é", "中", "😀", "xyz", " ", "ñandú"];
    let length = rng.below(90);
    let mut text = String::new();
    for _ in 0..length {
        text.push_str(PIECES[rng.below(PIECES.len() as u64)]);
    }
    text
}

#[test]
fn spilling_through_resizes_loses_no_text() {
    for case in 1..=120u64 {
        let mut rng = Rng(case * 104_729);
        let mut term = started(40, 10);
        term.set_spill_limits(45, 20);
        let mut reference = Terminal::new(grid(40, 10), palette(), 1_000_000);
        term.feed(b"run\r\n");
        term.feed(&mark(MarkerKind::CommandStart, "run"));
        for _ in 0..(40 + rng.below(80)) {
            let text = random_text(&mut rng);
            let line = if rng.below(4) == 0 {
                text
            } else {
                format!("{text}\r\n")
            };
            for chunk in line.as_bytes().chunks(1 + rng.below(48)) {
                term.feed(chunk);
                reference.feed(chunk);
            }
            if rng.below(5) == 0 {
                let size = grid(
                    10 + u16::try_from(rng.below(110)).unwrap(),
                    3 + u16::try_from(rng.below(40)).unwrap(),
                );
                term.resize(size);
                reference.resize(size);
            }
        }
        let (_, spilled) = term.running_block().unwrap();
        let mut ours: Vec<(String, bool)> = spilled
            .iter()
            .map(|line| (line.text().to_string(), line.continues()))
            .collect();
        ours.extend(term.live_lines().into_iter().map(|text| (text, false)));
        let mut expected = reference.live_lines();
        let mut ours = joined(ours.into_iter());
        while ours.last().is_some_and(String::is_empty) {
            ours.pop();
        }
        while expected.last().is_some_and(String::is_empty) {
            expected.pop();
        }
        let first = ours
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(ours.len().min(expected.len()));
        assert!(
            ours == expected,
            "case {case}: {} vs {} lines, first difference at {first}: {:?} vs {:?}",
            ours.len(),
            expected.len(),
            ours.get(first),
            expected.get(first)
        );
    }
}

#[test]
fn restored_blocks_stay_above_new_ones_and_keep_their_output() {
    let mut earlier = started(40, 6);
    earlier.feed(&command("echo one", "one\r\n", "0"));
    earlier.feed(&command("echo two", "two\r\n", "3"));
    let old = earlier.blocks().to_vec();
    let mut classic = terminal(40, 6);
    assert!(!classic.restore_blocks(old.clone()));
    let mut term = blocks_terminal(40, 6);
    assert!(term.restore_blocks(old));
    let mut bytes = mark(MarkerKind::Ready, "zsh 5.9");
    bytes.extend(mark(MarkerKind::State, "/h"));
    bytes.extend(b"\r");
    bytes.extend(mark(MarkerKind::EditorReady, ""));
    term.feed(&bytes);
    term.feed(&command("echo three", "three\r\n", "0"));
    let blocks = term.blocks();
    let commands: Vec<&str> = blocks
        .iter()
        .map(|block| block.info.command.as_str())
        .collect();
    assert_eq!(commands, vec!["echo one", "echo two", "echo three"]);
    let ids: Vec<u64> = blocks.iter().map(|block| block.info.id.0).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(term.is_restored(blocks[0].info.id));
    assert!(term.is_restored(blocks[1].info.id));
    assert!(!term.is_restored(blocks[2].info.id));
    assert_eq!(texts(&blocks[1]), vec!["two"]);
    assert_eq!(blocks[1].info.exit, Some(3));
    assert!(!term.restore_blocks(Vec::new()));
}

#[test]
fn stored_blocks_show_as_finished_ones_with_nothing_running() {
    let mut earlier = started(40, 6);
    earlier.feed(&command("echo one", "one\r\n", "0"));
    earlier.feed(&command("echo two", "two\r\n", "3"));
    let mut old = earlier.blocks().to_vec();
    old[1]
        .lines
        .insert(0, FrozenLine::notice("earlier output was not kept"));
    let mut term = terminal(40, 6);
    term.show_stored_blocks(old);
    assert_eq!(term.phase(), Some(Phase::Idle));
    assert!(term.running_block().is_none());
    let blocks = term.blocks();
    let commands: Vec<&str> = blocks
        .iter()
        .map(|block| block.info.command.as_str())
        .collect();
    assert_eq!(commands, vec!["echo one", "echo two"]);
    assert!(blocks.iter().all(|block| !term.is_restored(block.info.id)));
    assert_eq!(
        texts(&blocks[1]),
        vec!["earlier output was not kept", "two"]
    );
    assert_eq!(blocks[1].info.exit, Some(3));
    assert_eq!(term.live_rows(0, 6, None).1, None);
}

#[test]
fn notice_lines_survive_the_codec() {
    let line = FrozenLine::notice("No output · ñandú");
    assert_eq!(line.text(), "No output · ñandú");
    let mut block = started(40, 6);
    block.feed(&command("true", "", "0"));
    let mut stored = block.blocks()[0].clone();
    stored.lines = vec![line.clone()];
    let decoded = decode_block(&encode_block(&stored)).unwrap();
    assert_eq!(decoded.lines, vec![line]);
}
