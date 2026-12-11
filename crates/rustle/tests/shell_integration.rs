#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustle_core::color::Rgba;
use rustle_core::shell::{MarkerKind, ShellMarker};
use rustle_pty::{PtyCallbacks, PtyHandle, PtySize, SpawnSpec};
use rustle_shell::{
    CommandIndex, Dialect, INTEGRATION_FILES, LaunchRequest, PathScanner, ShellKind, ShellMetadata,
    analyze, launch,
};
use rustle_term::{GridSize, Palette, SharedTerminal, Terminal};

const NONCE: &str = "5ca1ab1e0ddba11c0ffee00d15ea5e01";
const TIMEOUT: Duration = Duration::from_secs(15);
static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustle-shell-test-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Shell {
    pty: PtyHandle,
    terminal: SharedTerminal,
    markers: Arc<Mutex<Vec<ShellMarker>>>,
    seen: usize,
    dir: TempDir,
}

struct Options<'a> {
    program: &'a str,
    files: &'a [(&'a str, &'a str)],
    user_zdotdir: Option<&'a str>,
    env: &'a [(&'a str, &'a str)],
}

impl<'a> Options<'a> {
    fn new(program: &'a str) -> Self {
        Self {
            program,
            files: &[],
            user_zdotdir: None,
            env: &[],
        }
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

impl Shell {
    fn start(options: Options<'_>) -> Self {
        let dir = TempDir::new();
        let home = dir.0.join("home");
        let integration = dir.0.join("integration");
        for file in INTEGRATION_FILES {
            let path = integration.join(file.path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, file.contents).unwrap();
        }
        fs::create_dir_all(&home).unwrap();
        for (name, contents) in options.files {
            let path = dir.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        let user_zdotdir = options
            .user_zdotdir
            .map(|name| dir.0.join(name).to_string_lossy().into_owned());
        let program = PathBuf::from(options.program);
        let launch = launch(LaunchRequest {
            program: &program,
            integration_dir: &integration,
            nonce: NONCE,
            inherited_zdotdir: user_zdotdir.as_deref(),
        });
        let mut env = launch.env.clone();
        env.extend([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("LANG".to_string(), "en_US.UTF-8".to_string()),
            ("TERM".to_string(), "xterm-256color".to_string()),
            (
                "BASH_SILENCE_DEPRECATION_WARNING".to_string(),
                "1".to_string(),
            ),
        ]);
        env.extend(
            options
                .env
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string())),
        );
        let mut env_remove = launch.env_remove.clone();
        env_remove.extend(["ZDOTDIR", "HISTFILE", "PROMPT_COMMAND"].map(String::from));
        env_remove.retain(|key| !env.iter().any(|(name, _)| name == key));
        let spec = SpawnSpec {
            program: program.clone(),
            argv0: Some(launch.argv0.clone()),
            args: launch.args.clone(),
            cwd: home,
            env,
            env_remove,
            size: PtySize {
                cols: 300,
                rows: 30,
                cell_width: 8,
                cell_height: 16,
            },
        };
        let mut terminal = Terminal::new(
            GridSize {
                columns: 300,
                rows: 30,
                cell_width: 8,
                cell_height: 16,
            },
            palette(),
            5000,
        );
        terminal.set_marker_nonce(NONCE);
        let terminal = SharedTerminal::new(terminal);
        let markers = Arc::new(Mutex::new(Vec::new()));
        let output_terminal = terminal.clone();
        let output_markers = Arc::clone(&markers);
        let pty = PtyHandle::spawn(
            spec,
            PtyCallbacks {
                output: Box::new(move |bytes, writer| {
                    let (found, replies) = {
                        let mut terminal = output_terminal.lock();
                        terminal.feed(bytes);
                        (terminal.take_markers(), terminal.take_replies())
                    };
                    writer.write(replies);
                    output_markers.lock().unwrap().extend(found);
                }),
                closed: Box::new(|| {}),
                exited: Box::new(|_| {}),
            },
        )
        .unwrap();
        let mut shell = Self {
            pty,
            terminal,
            markers,
            seen: 0,
            dir,
        };
        shell.wait_prompt();
        shell
    }

    fn home(&self) -> String {
        self.dir.0.join("home").to_string_lossy().into_owned()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.0.join(name)
    }

    fn wait_until(&self, what: &str, mut done: impl FnMut(&[ShellMarker]) -> bool) {
        let start = Instant::now();
        loop {
            if done(&self.markers.lock().unwrap()[self.seen..]) {
                return;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timed out waiting for {what}; markers {:?}; screen:\n{}",
                self.markers.lock().unwrap(),
                self.screen()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_prompt(&mut self) -> Vec<ShellMarker> {
        self.wait_until("a prompt", |markers| {
            markers.iter().any(|m| m.kind == MarkerKind::EditorReady)
        });
        let markers = self.markers.lock().unwrap();
        let end = self.seen
            + markers[self.seen..]
                .iter()
                .position(|m| m.kind == MarkerKind::EditorReady)
                .unwrap()
            + 1;
        let taken = markers[self.seen..end].to_vec();
        self.seen = end;
        taken
    }

    fn run(&mut self, command: &str) -> Vec<ShellMarker> {
        self.pty.write(format!("{command}\r").into_bytes());
        self.wait_prompt()
    }

    fn screen(&self) -> String {
        let terminal = self.terminal.lock();
        (0..30)
            .map(|row| terminal.row_text(row))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn output_of(&mut self, command: &str) -> String {
        self.run("printf '\\033[H\\033[2J'");
        self.run(command);
        self.screen()
    }
}

fn kinds(markers: &[ShellMarker]) -> Vec<MarkerKind> {
    markers.iter().map(|marker| marker.kind).collect()
}

fn payload(markers: &[ShellMarker], kind: MarkerKind) -> Option<String> {
    markers
        .iter()
        .find(|marker| marker.kind == kind)
        .map(ShellMarker::text)
}

fn metadata(markers: &[ShellMarker]) -> Option<ShellMetadata> {
    markers
        .iter()
        .find(|marker| marker.kind == MarkerKind::Metadata)
        .map(|marker| ShellMetadata::parse(&marker.payload))
}

struct DiskScanner;

impl PathScanner for DiskScanner {
    fn executables(&self, directory: &Path) -> Vec<String> {
        fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                fs::metadata(entry.path())
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    }

    fn is_directory(&self, path: &Path) -> bool {
        path.is_dir()
    }
}

const LINTED: &str = "ll | grep x && mkcd d; cd /tmp; git status; ./run.sh; $EDITOR f; command ls; \
                      FOO=1 printenv FOO; if true; then echo; fi; gti; lsx -l; projects";

fn latest_metadata(shell: &Shell) -> ShellMetadata {
    let markers = shell.markers.lock().unwrap();
    metadata(&markers.iter().rev().cloned().collect::<Vec<_>>()).unwrap()
}

fn lint(shell: &Shell, kind: ShellKind, text: &str) -> (Vec<String>, bool) {
    let meta = latest_metadata(shell);
    let analysis = analyze(text, Dialect::new(kind, &meta));
    let home = PathBuf::from(shell.home());
    let unknown = CommandIndex::new(&meta, &DiskScanner)
        .unknown(&analysis.commands, None, Some(&home), &DiskScanner)
        .into_iter()
        .map(|range| text[range].to_string())
        .collect();
    (unknown, analysis.complete)
}

fn check_command_cycle(shell: &mut Shell) {
    let markers = shell.run("echo hi");
    assert_eq!(
        kinds(&markers),
        vec![
            MarkerKind::CommandStart,
            MarkerKind::CommandEnd,
            MarkerKind::State,
            MarkerKind::EditorReady
        ]
    );
    assert_eq!(
        payload(&markers, MarkerKind::CommandStart).unwrap(),
        "echo hi"
    );
    assert_eq!(payload(&markers, MarkerKind::CommandEnd).unwrap(), "0");
    assert_eq!(payload(&markers, MarkerKind::State).unwrap(), shell.home());

    let markers = shell.run("false");
    assert_eq!(payload(&markers, MarkerKind::CommandEnd).unwrap(), "1");

    let markers = shell.run("cd / && (exit 7)");
    assert_eq!(
        payload(&markers, MarkerKind::CommandStart).unwrap(),
        "cd / && (exit 7)"
    );
    assert_eq!(payload(&markers, MarkerKind::CommandEnd).unwrap(), "7");
    assert_eq!(payload(&markers, MarkerKind::State).unwrap(), "/");

    let markers = shell.run("");
    assert_eq!(
        kinds(&markers),
        vec![MarkerKind::State, MarkerKind::EditorReady]
    );

    let text = "printf '%s|' \"ñ 中 😀\" 'a;b' $'\\e'x";
    let markers = shell.run(text);
    assert_eq!(payload(&markers, MarkerKind::CommandStart).unwrap(), text);

    let markers = shell.run("clear");
    assert!(kinds(&markers).contains(&MarkerKind::Clear));
}

fn check_hidden_environment(shell: &mut Shell, zdotdir: &str) {
    let screen = shell.output_of(
        "printf '<%s|%s|%s|%s>\\n' \"${ZDOTDIR-unset}\" \"${RUSTLE_NONCE-gone}\" \"${RUSTLE_USER_ZDOTDIR-gone}\" \"$(env | grep -c RUSTLE_)\"",
    );
    let expected = format!("<{zdotdir}|gone|gone|0>");
    assert!(
        screen.contains(&expected),
        "missing {expected} in\n{screen}"
    );
}

#[test]
fn zsh_reports_ready_commands_exit_codes_and_cwd() {
    let mut shell = Shell::start(Options::new("/bin/zsh"));
    let start = shell.markers.lock().unwrap().clone();
    assert_eq!(start[0].kind, MarkerKind::Ready);
    assert!(start[0].text().starts_with("zsh 5."), "{:?}", start[0]);
    assert_eq!(payload(&start, MarkerKind::State).unwrap(), shell.home());
    let meta = metadata(&start).unwrap();
    assert!(meta.builtins.iter().any(|name| name == "cd"));
    assert!(meta.reserved.iter().any(|name| name == "if"));
    assert!(!meta.path.is_empty());
    check_command_cycle(&mut shell);
    check_hidden_environment(&mut shell, "unset");
    let screen = shell.output_of("print -r -- \"[$PS1][$RPS1][$PS2]\"");
    assert!(screen.contains("[][][]"), "{screen}");
}

#[test]
fn zsh_restores_user_zdotdir_and_reads_each_user_file_once() {
    let log = "printf '%s\\n' \"$0:$ZDOTDIR\" >> \"$HOME/../order.log\"";
    let files = [
        ("conf/.zshenv", log),
        ("conf/.zprofile", log),
        ("conf/.zshrc", log),
        ("conf/.zlogin", log),
    ];
    let mut options = Options::new("/bin/zsh");
    options.files = &files;
    options.user_zdotdir = Some("conf");
    let mut shell = Shell::start(options);
    let conf = shell.path("conf").to_string_lossy().into_owned();
    let order = fs::read_to_string(shell.path("order.log")).unwrap();
    let names: Vec<&str> = order
        .lines()
        .map(|line| line.rsplit('/').next().unwrap_or_default())
        .collect();
    assert!(
        order
            .lines()
            .all(|line| line.ends_with(&format!(":{conf}"))),
        "{order}"
    );
    assert_eq!(names.len(), 4, "{order}");
    check_hidden_environment(&mut shell, &conf);
}

#[test]
fn zsh_survives_an_rc_that_replaces_hooks_widgets_and_prompt() {
    let rc = r#"
my_precmd() { MY_PRECMD=$((MY_PRECMD + 1)) }
precmd_functions=(my_precmd)
preexec_functions=()
my_line_init() { MY_WIDGET=yes }
zle -N zle-line-init my_line_init
PS1='%n@%m %# '
RPS1='right'
setopt correct
alias ll='ls -l'
mkcd() { mkdir -p "$1" && cd "$1" }
"#;
    let files = [("home/.zshrc", rc)];
    let mut options = Options::new("/bin/zsh");
    options.files = &files;
    let mut shell = Shell::start(options);
    let start = shell.markers.lock().unwrap().clone();
    assert!(kinds(&start).contains(&MarkerKind::Ready));
    let meta = metadata(&start).unwrap();
    assert!(
        meta.aliases
            .contains(&("ll".to_string(), "ls -l".to_string()))
    );
    assert!(meta.functions.iter().any(|name| name == "mkcd"));
    assert!(
        !meta
            .functions
            .iter()
            .any(|name| name.starts_with("__rustle"))
    );
    check_command_cycle(&mut shell);
    let screen = shell.output_of("print -r -- \"[$PS1][$RPS1][${MY_PRECMD:-0}][$MY_WIDGET]\"");
    assert!(screen.contains("[][]["), "{screen}");
    assert!(
        !screen.contains("[0]") && screen.contains("][yes]"),
        "{screen}"
    );

    let markers = shell.run("alias gs='git status'");
    let meta = metadata(&markers).expect("metadata is resent after a change");
    assert!(
        meta.aliases
            .contains(&("gs".to_string(), "git status".to_string()))
    );
    let markers = shell.run("true");
    assert!(
        metadata(&markers).is_none(),
        "unchanged metadata is not resent"
    );
}

#[test]
fn bash_reports_ready_commands_exit_codes_and_cwd() {
    let mut shell = Shell::start(Options::new("/bin/bash"));
    let start = shell.markers.lock().unwrap().clone();
    let ready = start
        .iter()
        .find(|marker| marker.kind == MarkerKind::Ready)
        .unwrap();
    assert!(ready.text().starts_with("bash 3.2"), "{ready:?}");
    let meta = metadata(&start).unwrap();
    assert!(meta.builtins.iter().any(|name| name == "cd"));
    assert!(meta.reserved.iter().any(|name| name == "if"));
    check_command_cycle(&mut shell);
    check_hidden_environment(&mut shell, "unset");
    let markers = shell.run("a=1; echo $a | cat");
    assert_eq!(
        kinds(&markers)
            .iter()
            .filter(|kind| **kind == MarkerKind::CommandStart)
            .count(),
        1
    );
}

#[test]
fn bash_keeps_user_login_files_prompt_command_and_traps() {
    let profile = r#"
echo profile >> "$HOME/../order.log"
PROMPT_COMMAND='USER_PC=$((USER_PC + 1))'
trap 'USER_DEBUG=$((USER_DEBUG + 1))' DEBUG
trap 'echo exit-trap >> "$HOME/../order.log"' EXIT
HISTCONTROL=ignorespace
alias ll='ls -l'
"#;
    let files = [
        ("home/.bash_profile", profile),
        ("home/.profile", "echo wrong >> \"$HOME/../order.log\""),
        ("home/.bash_logout", "echo logout >> \"$HOME/../order.log\""),
    ];
    let mut options = Options::new("/bin/bash");
    options.files = &files;
    let mut shell = Shell::start(options);
    let meta = metadata(&shell.markers.lock().unwrap()).unwrap();
    assert!(
        meta.aliases
            .contains(&("ll".to_string(), "ls -l".to_string()))
    );
    check_command_cycle(&mut shell);
    let screen = shell.output_of("echo \"[$PS1][${USER_PC:-0}][${USER_DEBUG:-0}]\"");
    assert!(screen.contains("[]["), "{screen}");
    assert!(!screen.contains("[0]"), "{screen}");

    let markers = shell.run(" echo hidden-from-history");
    assert_eq!(
        payload(&markers, MarkerKind::CommandStart).unwrap(),
        "echo hidden-from-history"
    );

    shell.pty.write(b"exit\r".to_vec());
    let start = Instant::now();
    while !shell.pty.has_exited() && start.elapsed() < TIMEOUT {
        std::thread::sleep(Duration::from_millis(10));
    }
    let order = fs::read_to_string(shell.path("order.log")).unwrap();
    assert_eq!(order, "profile\nexit-trap\nlogout\n");
}

#[test]
fn zsh_lint_knows_path_aliases_functions_builtins_and_options() {
    let rc = "alias ll='ls -l'\nmkcd() { mkdir -p \"$1\" }\n";
    let files = [("conf/.zshrc", rc), ("home/projects/.keep", "")];
    let mut options = Options::new("/bin/zsh");
    options.files = &files;
    options.user_zdotdir = Some("conf");
    let mut shell = Shell::start(options);
    let zsh = ShellKind::Zsh;
    assert_eq!(lint(&shell, zsh, LINTED).0, vec!["gti", "lsx", "projects"]);
    assert_eq!(
        lint(&shell, zsh, "echo a # it's"),
        (Vec::new(), false),
        "comments are off by default in interactive zsh"
    );
    shell.run(
        "setopt interactivecomments autocd; alias -s md=cat; alias gs='git status'; unalias ll",
    );
    assert_eq!(lint(&shell, zsh, LINTED).0, vec!["ll", "gti", "lsx"]);
    assert_eq!(
        lint(&shell, zsh, "gs; notes.md; ..; echo a # it's"),
        (Vec::new(), true)
    );
}

#[test]
fn bash_lint_knows_path_aliases_functions_and_builtins() {
    let profile = "alias ll='ls -l'\nmkcd() { mkdir -p \"$1\"; }\n";
    let files = [("home/.bash_profile", profile), ("home/projects/.keep", "")];
    let mut options = Options::new("/bin/bash");
    options.files = &files;
    let mut shell = Shell::start(options);
    let bash = ShellKind::Bash;
    assert_eq!(lint(&shell, bash, LINTED).0, vec!["gti", "lsx", "projects"]);
    assert_eq!(lint(&shell, bash, "echo a # it's"), (Vec::new(), true));
    shell.run("alias gs='git status'; unalias ll; unset -f mkcd");
    assert_eq!(lint(&shell, bash, "gs; ll; mkcd x").0, vec!["ll", "mkcd"]);
}

#[test]
fn markers_with_another_nonce_are_ignored() {
    let mut shell = Shell::start(Options::new("/bin/zsh"));
    let markers = shell.run("printf '\\033]7777;feedface;D;30\\007'");
    assert_eq!(
        kinds(&markers),
        vec![
            MarkerKind::CommandStart,
            MarkerKind::CommandEnd,
            MarkerKind::State,
            MarkerKind::EditorReady
        ]
    );
    assert_eq!(shell.terminal.lock().foreign_markers(), 1);
}
