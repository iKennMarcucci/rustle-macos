#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rustle_term::{Block, BlockId, BlockKind, Phase, Terminal, decode_block, encode_block};
use support::terminal;

const NONCE: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
const HOME: &str = "/private/tmp/rustle-fixture/home";
const REPO: &str = "/private/tmp/rustle-fixture/home/repo";
const STOCK: [&str; 2] = ["zsh-stock.bin", "bash-3.2-stock.bin"];
const THEMED: [&str; 3] = [
    "zsh-oh-my-zsh.bin",
    "zsh-powerlevel10k.bin",
    "zsh-starship.bin",
];
const INIT: &str = "mkdir repo && git -C repo init -q -b main";
const SPINNER: &str = r"for c in '|' / - '\' '|' / - '\'; do printf '\r%s working' $c; sleep 0.03; done; printf '\r\033[Kdone\n'";
const BAR: &str = r"for i in 0 1 2 3 4 5 6 7 8 9 10; do printf '\r[%-10.*s] %3d%%' $i '##########' $((i * 10)); sleep 0.02; done; echo";
const TASKS: &str = r"for i in 1 2 3; do printf 'task a %d\ntask b %d\n\033[2A' $i $i; sleep 0.02; done; printf '\n\n'";
const STYLED: &str = r"printf '\033[1;31mred\033[0m \033]8;;https://example.com\033\\link\033]8;;\033\\ \303\261 \344\270\255\n'";
const LONG: &str = "printf 'a%.0s' $(seq 1 500); echo";
const PROGRESS: &str = r"for i in 1 2 3; do printf '\r%d%%' $((i * 33)); sleep 0.05; done; echo";
const ALT: &str = r"printf '\033[?1049h\033[2Jalt\033[?1049l'; echo back";
const LEFT_IN_ALT: &str = r"printf 'left in alt\033[?1049h\033[?1000h\033[?25l\033[2Jinside'";
const SYNCED: &str = r"printf '\033[?2026hsynced\n\033[?2026l'";
const JOB: &str = "(sleep 0.3; echo bg-done) &";

type Summary = (BlockKind, String, Option<i32>, String, Vec<String>);

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

fn player(spill: Option<(usize, usize)>) -> Terminal {
    let mut term = terminal(100, 30);
    term.set_marker_nonce(NONCE);
    term.start_shell_blocks();
    if let Some((spill_at, keep)) = spill {
        term.set_spill_limits(spill_at, keep);
    }
    term
}

fn normalize(line: &str) -> String {
    match line.strip_prefix("[1] ") {
        Some(pid) if pid.chars().all(|c| c.is_ascii_digit()) => "[1] PID".to_string(),
        _ => line.to_string(),
    }
}

fn summarize(block: &Block) -> Summary {
    (
        block.info.kind,
        block.info.command.clone(),
        block.info.exit,
        block.info.cwd.clone(),
        block
            .lines
            .iter()
            .map(|line| normalize(line.text()))
            .collect(),
    )
}

fn observe(bytes: &[u8], spill: Option<(usize, usize)>) -> (Vec<Block>, Terminal) {
    let mut term = player(spill);
    let mut seen = HashSet::new();
    let mut observed = Vec::new();
    for byte in bytes {
        term.feed(std::slice::from_ref(byte));
        for block in term.blocks() {
            if seen.insert(block.info.id) {
                observed.push(block.clone());
            }
        }
    }
    term.finish();
    for block in term.blocks() {
        if seen.insert(block.info.id) {
            observed.push(block.clone());
        }
    }
    (observed, term)
}

fn command(text: &str, exit: Option<i32>, cwd: &str, lines: &[&str]) -> Summary {
    (
        BlockKind::Command,
        text.to_string(),
        exit,
        cwd.to_string(),
        lines.iter().map(ToString::to_string).collect(),
    )
}

fn background(cwd: &str, lines: &[&str]) -> Summary {
    (
        BlockKind::Background,
        String::new(),
        None,
        cwd.to_string(),
        lines.iter().map(ToString::to_string).collect(),
    )
}

struct Differences {
    amp_done: &'static str,
    job_done: &'static [&'static str],
    late_notice: Option<&'static str>,
    exit_output: &'static [&'static str],
}

fn expected(shell: &Differences) -> Vec<Summary> {
    let numbers: Vec<String> = (1..=300).map(|n| n.to_string()).collect();
    let long = "a".repeat(500);
    let mut blocks = vec![
        command("echo hello", Some(0), HOME, &["hello"]),
        command("false", Some(1), HOME, &[]),
        command(STYLED, Some(0), HOME, &["red link ñ 中"]),
        (
            BlockKind::Command,
            "seq 1 300".to_string(),
            Some(0),
            HOME.to_string(),
            numbers,
        ),
        command(LONG, Some(0), HOME, &[long.as_str()]),
        command(PROGRESS, Some(0), HOME, &["99%"]),
        command(ALT, Some(0), HOME, &["back"]),
        command(LEFT_IN_ALT, Some(0), HOME, &["left in alt"]),
        command(SYNCED, Some(0), HOME, &["synced"]),
        command("(echo sub)", Some(0), HOME, &["sub"]),
        command("echo amp &", Some(0), HOME, &["[1] PID", "amp"]),
        background(HOME, &[shell.amp_done]),
        command("cd /tmp", Some(0), HOME, &[]),
        command(JOB, Some(0), "/tmp", &["[1] PID"]),
        background("/tmp", shell.job_done),
        command("echo after", Some(0), "/tmp", &["after"]),
    ];
    blocks.extend(shell.late_notice.map(|line| background("/tmp", &[line])));
    blocks.extend([
        command("echo doomed", Some(0), "/tmp", &["doomed"]),
        command("echo post-clear", Some(0), "/tmp", &["post-clear"]),
        command("sh -c 'exit 3'", Some(3), "/tmp", &[]),
        command("exit", None, "/tmp", shell.exit_output),
    ]);
    blocks
}

fn check_session(name: &str, wanted: &[Summary]) {
    let (observed, term) = observe(&fixture(name), None);
    let summaries: Vec<Summary> = observed.iter().map(summarize).collect();
    for (index, (got, want)) in summaries.iter().zip(wanted).enumerate() {
        assert_eq!(got, want, "{name} block {index}");
    }
    assert_eq!(summaries.len(), wanted.len(), "{name}");
    let styled = &observed[2].lines[0];
    assert_eq!(styled.hyperlink_at(4), Some("https://example.com"));
    assert_eq!(styled.hyperlink_at(3), None);
    let remaining: Vec<&str> = term
        .blocks()
        .iter()
        .map(|block| block.info.command.as_str())
        .collect();
    assert_eq!(remaining, vec!["echo post-clear", "sh -c 'exit 3'", "exit"]);
    assert_eq!(term.phase(), Some(Phase::Idle));
    assert!(!term.modes().alt_screen);
    assert_eq!(term.cwd(), "/tmp");
}

#[test]
fn stock_zsh_session_becomes_the_expected_blocks() {
    check_session(
        "zsh-stock.bin",
        &expected(&Differences {
            amp_done: "[1]  + done       echo amp",
            job_done: &[
                "bg-done",
                "",
                "[1]  + done       ( sleep 0.3; echo bg-done; )",
            ],
            late_notice: None,
            exit_output: &[],
        }),
    );
}

fn themed() -> Vec<Summary> {
    vec![
        command("echo hello", Some(0), HOME, &["hello"]),
        command("false", Some(1), HOME, &[]),
        command(INIT, Some(0), HOME, &[]),
        command("cd repo", Some(0), HOME, &[]),
        command("echo in-repo", Some(0), REPO, &["in-repo"]),
        command(SPINNER, Some(0), REPO, &["done"]),
        command(BAR, Some(0), REPO, &["[##########] 100%"]),
        command(TASKS, Some(0), REPO, &["task a 3", "task b 3"]),
        command("sh -c 'exit 3'", Some(3), REPO, &[]),
        command("exit", None, REPO, &[]),
    ]
}

#[test]
fn themed_zsh_sessions_become_the_expected_blocks() {
    for name in THEMED {
        let (observed, term) = observe(&fixture(name), None);
        let summaries: Vec<Summary> = observed.iter().map(summarize).collect();
        assert_eq!(summaries, themed(), "{name}");
        assert_eq!(term.phase(), Some(Phase::Idle), "{name}");
        assert!(!term.modes().alt_screen, "{name}");
        assert_eq!(term.cwd(), REPO, "{name}");
    }
}

#[test]
fn spinners_and_progress_bars_never_shrink_or_stack() {
    for name in THEMED {
        let mut term = player(None);
        let mut started = false;
        let mut finished = 0;
        let mut live: Option<(BlockId, usize)> = None;
        let mut peaks: HashMap<BlockId, usize> = HashMap::new();
        for byte in fixture(name) {
            term.feed(&[byte]);
            started |= term.phase() != Some(Phase::Starting);
            assert!(
                !started || term.phase() != Some(Phase::Starting),
                "{name}: went back to the raw grid"
            );
            assert!(term.blocks().len() >= finished, "{name}: a block vanished");
            finished = term.blocks().len();
            let extent = term.live_extent();
            let rows = extent.history + extent.used;
            live = term.running_block().map(|(info, _)| {
                if let Some((id, last)) = live
                    && id == info.id
                {
                    assert!(rows >= last, "{name}: {} shrank", info.command);
                }
                let peak = peaks.entry(info.id).or_default();
                *peak = (*peak).max(extent.used);
                (info.id, rows)
            });
        }
        for block in term.blocks() {
            let rows: usize = block.lines.iter().map(|line| line.visual_rows(100)).sum();
            assert!(
                peaks.get(&block.info.id).copied().unwrap_or(0) <= rows + 1,
                "{name}: {} stacked rows",
                block.info.command
            );
        }
    }
}

#[test]
fn bash_3_2_session_becomes_the_expected_blocks() {
    check_session(
        "bash-3.2-stock.bin",
        &expected(&Differences {
            amp_done: "[1]+  Done                    echo amp",
            job_done: &["bg-done"],
            late_notice: Some("[1]+  Done                    ( sleep 0.3; echo bg-done )"),
            exit_output: &["exit"],
        }),
    );
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).unwrap()
    }
}

fn final_state(term: &Terminal) -> (Vec<Summary>, Vec<String>) {
    (
        term.blocks().iter().map(summarize).collect(),
        term.live_lines(),
    )
}

#[test]
fn random_read_sizes_replay_identically() {
    for name in STOCK.iter().chain(&THEMED) {
        let bytes = fixture(name);
        let mut whole = player(None);
        whole.feed(&bytes);
        whole.finish();
        let expected = final_state(&whole);
        for seed in 1..=25u64 {
            let mut rng = Rng(seed.wrapping_mul(6_364_136_223_846_793_005));
            let mut term = player(None);
            let mut index = 0;
            while index < bytes.len() {
                let size = (1 + rng.below(4096)).min(bytes.len() - index);
                term.feed(&bytes[index..index + size]);
                index += size;
            }
            term.finish();
            assert_eq!(final_state(&term), expected, "{name} seed {seed}");
        }
    }
}

#[test]
fn spilling_does_not_change_any_block() {
    for name in STOCK.iter().chain(&THEMED) {
        let bytes = fixture(name);
        let (plain, _) = observe(&bytes, None);
        let (spilled, _) = observe(&bytes, Some((20, 10)));
        let plain: Vec<Summary> = plain.iter().map(summarize).collect();
        let spilled: Vec<Summary> = spilled.iter().map(summarize).collect();
        assert_eq!(spilled, plain, "{name}");
    }
}

#[test]
fn recorded_blocks_survive_the_codec() {
    for name in STOCK.iter().chain(&THEMED) {
        let (observed, _) = observe(&fixture(name), None);
        for block in observed {
            assert_eq!(decode_block(&encode_block(&block)).unwrap(), block);
        }
    }
}
