#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustle_pty::{PtyCallbacks, PtyHandle, PtySize, SpawnSpec};
use rustle_shell::{Dialect, analyze};

const CORPUS: &str = include_str!("../../rustle-shell/tests/fixtures/completeness.txt");
const SETUP: &[u8] = b"PS1=$'\\x40P1\\x40'; PS2=$'\\x40P2\\x40'; PS3=$'\\x40P3\\x40'\n";
const TIMEOUT: Duration = Duration::from_secs(10);

struct Case {
    text: String,
    zsh: bool,
    bash: bool,
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn corpus() -> Vec<Case> {
    CORPUS
        .lines()
        .map(|line| Case {
            text: unescape(&line[4..]),
            zsh: line.starts_with('+'),
            bash: &line[2..3] == "+",
        })
        .collect()
}

fn prompts(output: &[u8]) -> Vec<u8> {
    output
        .windows(4)
        .filter(|window| window[0] == b'@' && window[1] == b'P' && window[3] == b'@')
        .map(|window| window[2])
        .collect()
}

fn complete_in(program: &str, text: &str, home: &Path) -> bool {
    let args: &[&str] = if program.ends_with("zsh") {
        &["-f", "-i"]
    } else {
        &["--norc", "--noprofile", "-i"]
    };
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&output);
    let pty = PtyHandle::spawn(
        SpawnSpec {
            program: PathBuf::from(program),
            argv0: None,
            args: args.iter().map(|arg| arg.to_string()).collect(),
            cwd: home.to_path_buf(),
            env: [
                ("HOME", home.to_str().unwrap()),
                ("HISTFILE", "/dev/null"),
                ("TERM", "dumb"),
                ("LANG", "en_US.UTF-8"),
                ("BASH_SILENCE_DEPRECATION_WARNING", "1"),
            ]
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
            env_remove: ["ZDOTDIR", "PROMPT_COMMAND", "BASH_ENV", "ENV"]
                .map(String::from)
                .to_vec(),
            clear_env: false,
            size: PtySize {
                cols: 200,
                rows: 40,
                cell_width: 8,
                cell_height: 16,
            },
        },
        PtyCallbacks {
            output: Box::new(move |bytes, _| sink.lock().unwrap().extend_from_slice(bytes)),
            closed: Box::new(|| {}),
            exited: Box::new(|_| {}),
        },
    )
    .unwrap();
    let wait = |count: usize| {
        let start = Instant::now();
        loop {
            let seen = prompts(&output.lock().unwrap());
            if seen.len() >= count {
                return seen;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "{program} gave no prompt for {text:?}: {:?}",
                String::from_utf8_lossy(&output.lock().unwrap())
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    pty.write(SETUP.to_vec());
    wait(1);
    pty.write(format!("{text}\n").into_bytes());
    let seen = wait(1 + text.split('\n').count());
    seen[text.split('\n').count()] != b'2'
}

#[test]
fn the_corpus_matches_real_zsh_and_bash() {
    let home = std::env::temp_dir().join(format!("rustle-oracle-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    let home = home.canonicalize().unwrap();
    let zsh = Dialect {
        zsh: true,
        comments: false,
    };
    let bash = Dialect {
        zsh: false,
        comments: true,
    };
    let mut wrong = Vec::new();
    for case in corpus() {
        let real = (
            complete_in("/bin/zsh", &case.text, &home),
            complete_in("/bin/bash", &case.text, &home),
        );
        let lexed = (
            analyze(&case.text, zsh).complete,
            analyze(&case.text, bash).complete,
        );
        if real != (case.zsh, case.bash) || lexed != real {
            wrong.push((case.text, real, lexed));
        }
    }
    let _ = fs::remove_dir_all(&home);
    assert!(wrong.is_empty(), "(text, shells, lexer): {wrong:#?}");
}
