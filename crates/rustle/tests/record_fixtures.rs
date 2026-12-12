#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustle_core::color::Rgba;
use rustle_core::shell::{MarkerKind, decode_hex, encode_hex, encode_marker};
use rustle_pty::{PtyCallbacks, PtyHandle, PtySize, SpawnSpec};
use rustle_shell::{INTEGRATION_FILES, LaunchRequest, launch};
use rustle_term::{GridSize, Palette, Terminal};

const NONCE: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
const ROOT: &str = "/private/tmp/rustle-fixture";
const VENDOR: &str = "/private/tmp/rustle-fixture/vendor";
const PATH_VALUE: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const COLUMNS: u16 = 100;
const ROWS: u16 = 30;
const TIMEOUT: Duration = Duration::from_secs(20);

enum Step {
    Type(&'static str),
    Idle(u64),
    Exit,
}

const SCRIPT: &[Step] = &[
    Step::Type("echo hello"),
    Step::Type("false"),
    Step::Type(
        r"printf '\033[1;31mred\033[0m \033]8;;https://example.com\033\\link\033]8;;\033\\ \303\261 \344\270\255\n'",
    ),
    Step::Type("seq 1 300"),
    Step::Type("printf 'a%.0s' $(seq 1 500); echo"),
    Step::Type(r"for i in 1 2 3; do printf '\r%d%%' $((i * 33)); sleep 0.05; done; echo"),
    Step::Type(r"printf '\033[?1049h\033[2Jalt\033[?1049l'; echo back"),
    Step::Type(r"printf 'left in alt\033[?1049h\033[?1000h\033[?25l\033[2Jinside'"),
    Step::Type(r"printf '\033[?2026hsynced\n\033[?2026l'"),
    Step::Type("(echo sub)"),
    Step::Type("echo amp &"),
    Step::Type(""),
    Step::Type("cd /tmp"),
    Step::Type("(sleep 0.3; echo bg-done) &"),
    Step::Idle(1500),
    Step::Type("echo after"),
    Step::Type("echo doomed"),
    Step::Type("clear"),
    Step::Type("echo post-clear"),
    Step::Type("sh -c 'exit 3'"),
    Step::Exit,
];

const THEMED_SCRIPT: &[Step] = &[
    Step::Type("echo hello"),
    Step::Type("false"),
    Step::Type("mkdir repo && git -C repo init -q -b main"),
    Step::Type("cd repo"),
    Step::Type("echo in-repo"),
    Step::Type(
        r"for c in '|' / - '\' '|' / - '\'; do printf '\r%s working' $c; sleep 0.03; done; printf '\r\033[Kdone\n'",
    ),
    Step::Type(
        r"for i in 0 1 2 3 4 5 6 7 8 9 10; do printf '\r[%-10.*s] %3d%%' $i '##########' $((i * 10)); sleep 0.02; done; echo",
    ),
    Step::Type(
        r"for i in 1 2 3; do printf 'task a %d\ntask b %d\n\033[2A' $i $i; sleep 0.02; done; printf '\n\n'",
    ),
    Step::Type(""),
    Step::Type("sh -c 'exit 3'"),
    Step::Exit,
];

#[derive(Clone, Copy)]
enum Profile {
    Stock,
    OhMyZsh,
    Powerlevel10k,
    Starship,
}

impl Profile {
    fn script(self) -> &'static [Step] {
        match self {
            Self::Stock => SCRIPT,
            _ => THEMED_SCRIPT,
        }
    }

    fn zshrc(self) -> Option<String> {
        let vendor = Path::new(VENDOR);
        let show = |path: PathBuf| {
            assert!(
                path.exists(),
                "missing {}: download it first",
                path.display()
            );
            path.display().to_string()
        };
        match self {
            Self::Stock => None,
            Self::OhMyZsh => Some(format!(
                "export ZSH={}\nZSH_THEME=robbyrussell\nzstyle ':omz:update' mode disabled\nplugins=(git)\nsource $ZSH/oh-my-zsh.sh\n",
                show(vendor.join("ohmyzsh"))
            )),
            Self::Powerlevel10k => Some(format!(
                "if [[ -r \"${{XDG_CACHE_HOME:-$HOME/.cache}}/p10k-instant-prompt-${{(%):-%n}}.zsh\" ]]; then\n  source \"${{XDG_CACHE_HOME:-$HOME/.cache}}/p10k-instant-prompt-${{(%):-%n}}.zsh\"\nfi\nsource {}\nsource {}\ntypeset -g POWERLEVEL9K_TRANSIENT_PROMPT=always\ntypeset -g POWERLEVEL9K_DISABLE_GITSTATUS=true\n",
                show(vendor.join("powerlevel10k/powerlevel10k.zsh-theme")),
                show(vendor.join("powerlevel10k/config/p10k-lean.zsh"))
            )),
            Self::Starship => Some(format!(
                "eval \"$({} init zsh)\"\n",
                show(vendor.join("bin/starship"))
            )),
        }
    }

    fn warms_up(self) -> bool {
        matches!(self, Self::Powerlevel10k)
    }
}

fn palette() -> Palette {
    Palette {
        ansi: [Rgba::from_hex(0x808080); 16],
        foreground: Rgba::from_hex(0xFFFFFF),
        background: Rgba::from_hex(0x000000),
        cursor: Rgba::from_hex(0xFFFFFF),
        link: Rgba::from_hex(0x00FFFF),
    }
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustle-term/tests/fixtures")
}

fn private_words() -> Vec<String> {
    let mut words = Vec::new();
    for key in ["USER", "LOGNAME"] {
        if let Ok(value) = std::env::var(key) {
            words.push(value);
        }
    }
    if let Ok(output) = std::process::Command::new("hostname").output() {
        let host = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if let Some((short, _)) = host.split_once('.') {
            words.push(short.to_string());
        }
        words.push(host);
    }
    words.retain(|word| word.len() >= 3);
    words
}

fn assert_private(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes).to_lowercase();
    for word in private_words() {
        let word = word.to_lowercase();
        assert!(!text.contains(&word), "recording contains a private word");
        assert!(
            !text.contains(&encode_hex(word.as_bytes())),
            "recording contains a private word in hex"
        );
    }
}

fn scrub_private(bytes: &[u8]) -> Vec<u8> {
    let mut words = private_words();
    words.sort_by_key(|word| std::cmp::Reverse(word.len()));
    let mut scrubbed = bytes.to_vec();
    for word in words {
        let needle = word.into_bytes();
        let mut next = Vec::with_capacity(scrubbed.len());
        let mut index = 0;
        while index < scrubbed.len() {
            let end = index + needle.len();
            if end <= scrubbed.len() && scrubbed[index..end].eq_ignore_ascii_case(&needle) {
                next.extend_from_slice(b"fixture");
                index = end;
            } else {
                next.push(scrubbed[index]);
                index += 1;
            }
        }
        scrubbed = next;
    }
    scrubbed
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn scrub_path(bytes: &[u8]) -> Vec<u8> {
    let prefix = format!("\x1b]7777;{NONCE};M;").into_bytes();
    let mut scrubbed = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(start) = find(rest, &prefix) {
        let body = &rest[start + prefix.len()..];
        let end = body.iter().position(|byte| *byte == 0x07).unwrap();
        let payload = decode_hex(&body[..end]).unwrap();
        let records: Vec<Vec<u8>> = payload
            .split(|byte| *byte == 0x1e)
            .map(|record| match record.starts_with(b"p\x1f") {
                true => format!("p\x1f{PATH_VALUE}").into_bytes(),
                false => record.to_vec(),
            })
            .collect();
        scrubbed.extend_from_slice(&rest[..start]);
        scrubbed.extend(encode_marker(
            NONCE,
            MarkerKind::Metadata,
            &records.join(&0x1e),
        ));
        rest = &body[end + 1..];
    }
    scrubbed.extend_from_slice(rest);
    scrubbed
}

fn record(program: &str, name: &str, profile: Profile) {
    let root = PathBuf::from(ROOT);
    let home = root.join("home");
    let integration = root.join("integration");
    for dir in [&home, &integration] {
        let _ = fs::remove_dir_all(dir);
    }
    fs::create_dir_all(&home).unwrap();
    for file in INTEGRATION_FILES {
        let path = integration.join(file.path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, file.contents).unwrap();
    }
    if let Some(zshrc) = profile.zshrc() {
        fs::write(home.join(".zshrc"), zshrc).unwrap();
    }
    if profile.warms_up() {
        session(program, &home, &integration, &[Step::Exit]);
    }
    let bytes = scrub_private(&scrub_path(&session(
        program,
        &home,
        &integration,
        profile.script(),
    )));
    assert_private(&bytes);
    fs::create_dir_all(fixtures_dir()).unwrap();
    fs::write(fixtures_dir().join(name), &bytes).unwrap();
    for dir in [&home, &integration] {
        let _ = fs::remove_dir_all(dir);
    }
}

fn session(program: &str, home: &Path, integration: &Path, script: &[Step]) -> Vec<u8> {
    let program = PathBuf::from(program);
    let launch = launch(LaunchRequest {
        program: &program,
        integration_dir: integration,
        nonce: NONCE,
        inherited_zdotdir: None,
        aliases: None,
    });
    let mut env = launch.env.clone();
    env.extend(
        [
            ("HOME", home.to_str().unwrap()),
            ("PATH", PATH_VALUE),
            ("LANG", "en_US.UTF-8"),
            ("TERM", "xterm-256color"),
            ("USER", "fixture"),
            ("LOGNAME", "fixture"),
            ("SHELL", program.to_str().unwrap()),
            ("BASH_SILENCE_DEPRECATION_WARNING", "1"),
        ]
        .map(|(key, value)| (key.to_string(), value.to_string())),
    );
    let env_remove = std::env::vars()
        .map(|(key, _)| key)
        .filter(|key| !env.iter().any(|(name, _)| name == key))
        .collect();
    let spec = SpawnSpec {
        program: program.clone(),
        argv0: Some(launch.argv0.clone()),
        args: launch.args.clone(),
        cwd: home.to_path_buf(),
        env,
        env_remove,
        clear_env: false,
        size: PtySize {
            cols: COLUMNS,
            rows: ROWS,
            cell_width: 8,
            cell_height: 16,
        },
    };
    let mut terminal = Terminal::new(
        GridSize {
            columns: COLUMNS,
            rows: ROWS,
            cell_width: 8,
            cell_height: 16,
        },
        palette(),
        1000,
    );
    terminal.set_marker_nonce(NONCE);
    let terminal = Arc::new(Mutex::new(terminal));
    let recording = Arc::new(Mutex::new(Vec::new()));
    let prompts = Arc::new(Mutex::new(0usize));
    let closed = Arc::new(AtomicBool::new(false));
    let output_terminal = Arc::clone(&terminal);
    let output_recording = Arc::clone(&recording);
    let output_prompts = Arc::clone(&prompts);
    let closed_flag = Arc::clone(&closed);
    let pty = PtyHandle::spawn(
        spec,
        PtyCallbacks {
            output: Box::new(move |bytes, writer| {
                output_recording.lock().unwrap().extend_from_slice(bytes);
                let mut terminal = output_terminal.lock().unwrap();
                terminal.feed(bytes);
                let found = terminal.take_markers();
                writer.write(terminal.take_replies());
                *output_prompts.lock().unwrap() += found
                    .iter()
                    .filter(|marker| marker.kind == MarkerKind::EditorReady)
                    .count();
            }),
            closed: Box::new(move || closed_flag.store(true, Ordering::SeqCst)),
            exited: Box::new(|_| {}),
        },
    )
    .unwrap();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < TIMEOUT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut expected = 1;
    wait("the first prompt", &|| *prompts.lock().unwrap() >= expected);
    for step in script {
        match step {
            Step::Type(command) => {
                pty.write(format!("{command}\r").into_bytes());
                expected += 1;
                wait(command, &|| *prompts.lock().unwrap() >= expected);
            }
            Step::Idle(millis) => std::thread::sleep(Duration::from_millis(*millis)),
            Step::Exit => {
                pty.write(b"exit\r".to_vec());
                wait("exit", &|| closed.load(Ordering::SeqCst));
            }
        }
    }
    std::thread::sleep(Duration::from_millis(100));
    recording.lock().unwrap().clone()
}

#[test]
#[ignore = "records fixtures from the shells installed on this machine"]
fn record_zsh() {
    record("/bin/zsh", "zsh-stock.bin", Profile::Stock);
}

#[test]
#[ignore = "records fixtures from the shells installed on this machine"]
fn record_bash() {
    record("/bin/bash", "bash-3.2-stock.bin", Profile::Stock);
}

#[test]
#[ignore = "records fixtures with oh-my-zsh from the vendor folder"]
fn record_oh_my_zsh() {
    record("/bin/zsh", "zsh-oh-my-zsh.bin", Profile::OhMyZsh);
}

#[test]
#[ignore = "records fixtures with powerlevel10k from the vendor folder"]
fn record_powerlevel10k() {
    record("/bin/zsh", "zsh-powerlevel10k.bin", Profile::Powerlevel10k);
}

#[test]
#[ignore = "records fixtures with starship from the vendor folder"]
fn record_starship() {
    record("/bin/zsh", "zsh-starship.bin", Profile::Starship);
}
