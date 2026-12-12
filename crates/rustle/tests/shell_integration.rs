#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustle_alias::{Alias, delete, save};
use rustle_core::color::Rgba;
use rustle_core::shell::{MarkerKind, ShellMarker};
use rustle_pty::{PtyCallbacks, PtyHandle, PtySize, SpawnSpec};
use rustle_shell::{
    CommandIndex, Delivery, Dialect, INTEGRATION_FILES, LaunchRequest, PathScanner, ShellKind,
    ShellMetadata, analyze, deliver, launch, parse_history, run_file, sanitize,
};
use rustle_store::FileAliasFs;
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
    blocks: bool,
    aliases: bool,
}

impl<'a> Options<'a> {
    fn new(program: &'a str) -> Self {
        Self {
            program,
            files: &[],
            user_zdotdir: None,
            env: &[],
            blocks: false,
            aliases: false,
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
            aliases: options
                .aliases
                .then(|| home.join(".config/rustle/aliases.sh"))
                .as_deref(),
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
            clear_env: false,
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
        if options.blocks {
            terminal.start_shell_blocks();
        }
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

    fn submit(&mut self, kind: ShellKind, text: &str) -> Vec<ShellMarker> {
        let shown = sanitize(text);
        assert!(
            self.terminal.lock().submit(&shown),
            "editor not ready for {text:?}"
        );
        let keys = match deliver(text, kind) {
            Delivery::Keys(keys) => keys,
            Delivery::File(body) => {
                let path = self.path(&format!("run-{}", NEXT_DIR.fetch_add(1, Ordering::SeqCst)));
                fs::write(&path, body).unwrap();
                fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
                run_file(path.to_str().unwrap())
            }
        };
        self.pty.write(keys);
        self.wait_prompt()
    }

    fn last_block(&self) -> (String, Option<i32>, Vec<String>) {
        let terminal = self.terminal.lock();
        let block = terminal.blocks().last().unwrap();
        (
            block.info.command.clone(),
            block.info.exit,
            block
                .lines
                .iter()
                .map(|line| line.text().to_string())
                .collect(),
        )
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

fn check_submission(shell: &mut Shell, kind: ShellKind, text: &str, output: &[&str], exit: i32) {
    let blocks = shell.terminal.lock().blocks().len();
    let markers = shell.submit(kind, text);
    let starts = kinds(&markers)
        .iter()
        .filter(|kind| matches!(kind, MarkerKind::CommandStart | MarkerKind::LateStart))
        .count();
    assert_eq!(starts, 1, "{text:?} gave {markers:?}");
    assert_eq!(shell.terminal.lock().blocks().len(), blocks + 1, "{text:?}");
    let (command, code, lines) = shell.last_block();
    assert_eq!(command, sanitize(text));
    assert_eq!(code, Some(exit), "{text:?}");
    assert_eq!(lines, output, "{text:?}");
}

fn check_submissions(shell: &mut Shell, kind: ShellKind) {
    let large = format!("x='{}'; echo ${{#x}}", "a".repeat(100_000));
    let cases: &[(&str, &[&str], i32)] = &[
        ("echo hi", &["hi"], 0),
        ("x=\"a\tb\"; echo ${#x}", &["3"], 0),
        (
            "printf '<%s>' 'c$d' \"`echo e`\" \"$((1+1))\" \\$HOME",
            &["<c$d><e><2><$HOME>"],
            0,
        ),
        ("echo acción ñ 中文 😀", &["acción ñ 中文 😀"], 0),
        ("echo one\necho two", &["one", "two"], 0),
        ("cat <<EOF\nline $((1+1))\nEOF", &["line 2"], 0),
        (
            "cat <<-'EOF' | tr a-z A-Z\n\tkeep $x\n\tEOF",
            &["KEEP $X"],
            0,
        ),
        ("echo a \\\nb", &["a b"], 0),
        ("echo 'x\x1b[201~y'", &["x[201~y"], 0),
        (
            "echo 'https://x.y/?a=1&b=2#c'",
            &["https://x.y/?a=1&b=2#c"],
            0,
        ),
        ("(exit 3)", &[], 3),
        (
            "if true; then\n  echo yes\nelse\n  echo no\nfi",
            &["yes"],
            0,
        ),
        (&large, &["100000"], 0),
    ];
    for (text, output, exit) in cases {
        check_submission(shell, kind, text, output, *exit);
    }
    let markers = shell.submit(kind, "cd /tmp\npwd");
    assert_eq!(payload(&markers, MarkerKind::State).unwrap(), "/tmp");
    assert_eq!(shell.last_block().2, vec!["/tmp"]);

    let blocks = shell.terminal.lock().blocks().len();
    let markers = shell.submit(kind, "");
    assert!(!kinds(&markers).contains(&MarkerKind::CommandStart));
    assert_eq!(shell.terminal.lock().blocks().len(), blocks);
    assert!(shell.terminal.lock().editing());

    assert!(shell.terminal.lock().submit("sleep 0.3"));
    shell.pty.write(match deliver("sleep 0.3", kind) {
        Delivery::Keys(keys) => keys,
        Delivery::File(_) => unreachable!(),
    });
    assert!(!shell.terminal.lock().submit("echo early"));
    shell.wait_prompt();
    check_submission(shell, kind, "echo after", &["after"], 0);
}

fn check_vi_mode(shell: &mut Shell, kind: ShellKind, enable: &str) {
    check_submission(shell, kind, enable, &[], 0);
    check_submission(shell, kind, "echo insert", &["insert"], 0);
    shell.pty.write(b"\x1b".to_vec());
    std::thread::sleep(Duration::from_millis(600));
    check_submission(shell, kind, "echo command", &["command"], 0);
}

#[test]
fn zsh_runs_editor_submissions_as_one_command_each() {
    let rc = "autoload -Uz bracketed-paste-magic url-quote-magic\n\
              zle -N bracketed-paste bracketed-paste-magic\n\
              zle -N self-insert url-quote-magic\n";
    let files = [("conf/.zshrc", rc)];
    let mut options = Options::new("/bin/zsh");
    options.files = &files;
    options.user_zdotdir = Some("conf");
    options.blocks = true;
    let mut shell = Shell::start(options);
    check_submissions(&mut shell, ShellKind::Zsh);
    check_submission(&mut shell, ShellKind::Zsh, "bindkey -r '\\e[5999~'", &[], 0);
    check_submission(&mut shell, ShellKind::Zsh, "echo rebound", &["rebound"], 0);
    check_vi_mode(&mut shell, ShellKind::Zsh, "bindkey -v");
}

#[test]
fn bash_runs_editor_submissions_as_one_command_each() {
    let mut options = Options::new("/bin/bash");
    options.blocks = true;
    let mut shell = Shell::start(options);
    check_submissions(&mut shell, ShellKind::Bash);
    let runs: Vec<_> = fs::read_dir(&shell.dir.0)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("run-"))
        .collect();
    assert!(runs.is_empty(), "the run file was not removed");
    let markers = shell.submit(ShellKind::Bash, "# only\n# comments");
    assert!(!kinds(&markers).contains(&MarkerKind::CommandStart));
    check_vi_mode(&mut shell, ShellKind::Bash, "set -o vi");
}

const HISTORY_TEXTS: [&str; 5] = [
    "echo 'ñ 日本 🦀'",
    "for a in 1 2\ndo echo \"$a\"\ndone",
    ": colon first",
    "cat <<'EOF'\nheredoc body\nEOF",
    "echo \"two\nlines\"",
];
const BASH_3_HISTORY: [&str; 5] = [
    "echo 'ñ 日本 🦀'",
    "for a in 1 2; do echo \"$a\"; done",
    ": colon first",
    "cat <<'EOF'",
    "echo \"two\nlines\"",
];

fn check_history_file(
    shell: &mut Shell,
    kind: ShellKind,
    write: &str,
    file: &Path,
    expected: &[&str],
) {
    for text in HISTORY_TEXTS {
        shell.submit(kind, text);
    }
    shell.run(&format!("{write} '{}'", file.display()));
    let entries = parse_history(kind, &fs::read(file).unwrap());
    let first = entries
        .iter()
        .rposition(|entry| entry == expected[0])
        .unwrap_or_else(|| panic!("{entries:?}"));
    assert_eq!(
        &entries[first..first + expected.len()],
        expected,
        "{entries:?}"
    );
}

#[test]
fn zsh_history_files_read_back_as_submitted() {
    let mut options = Options::new("/bin/zsh");
    options.blocks = true;
    let mut shell = Shell::start(options);
    let named = latest_metadata(&shell).history_file;
    assert_eq!(named, format!("{}/.zsh_history", shell.home()));
    let plain = shell.path("plain_history");
    check_history_file(&mut shell, ShellKind::Zsh, "fc -W", &plain, &HISTORY_TEXTS);
    let plain_bytes = fs::read(&plain).unwrap();
    assert!(plain_bytes.windows(2).any(|pair| pair == b"\\:"));
    assert!(plain_bytes.contains(&0x83), "zsh metafies multibyte text");
    shell.run("setopt extended_history");
    let extended = shell.path("extended_history");
    check_history_file(
        &mut shell,
        ShellKind::Zsh,
        "fc -W",
        &extended,
        &HISTORY_TEXTS,
    );
    assert!(fs::read(&extended).unwrap().starts_with(b": "));
    shell.run("HISTFILE=relative");
    assert_eq!(latest_metadata(&shell).history_file, "relative");
}

#[test]
fn bash_history_files_read_back_as_submitted() {
    let mut options = Options::new("/bin/bash");
    options.blocks = true;
    let mut shell = Shell::start(options);
    let named = latest_metadata(&shell).history_file;
    assert_eq!(named, format!("{}/.bash_history", shell.home()));
    let plain = shell.path("plain_history");
    check_history_file(
        &mut shell,
        ShellKind::Bash,
        "history -w",
        &plain,
        &BASH_3_HISTORY,
    );
    shell.run("HISTTIMEFORMAT='%F '");
    let stamped = shell.path("stamped_history");
    check_history_file(
        &mut shell,
        ShellKind::Bash,
        "history -w",
        &stamped,
        &BASH_3_HISTORY,
    );
    let text = fs::read_to_string(&stamped).unwrap();
    assert!(
        text.lines().any(
            |line| line.starts_with('#') && line[1..].bytes().all(|byte| byte.is_ascii_digit())
        ),
        "{text}"
    );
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

fn alias_of(shell: &Shell, name: &str) -> Option<String> {
    latest_metadata(shell)
        .aliases
        .into_iter()
        .find(|(alias, _)| alias == name)
        .map(|(_, value)| value)
}

fn check_aliases(shell: &mut Shell, kind: ShellKind) {
    let home = PathBuf::from(shell.home());
    assert_eq!(alias_of(shell, "gs").as_deref(), Some("echo rustle-gs"));
    assert_eq!(alias_of(shell, "keep").as_deref(), Some("echo rc-keep"));
    check_submission(shell, kind, "gs", &["rustle-gs"], 0);
    save(
        &FileAliasFs,
        &home,
        None,
        Alias::new("hi", "echo 'hello  there'", Some("Greets")),
    )
    .unwrap();
    let markers = shell.submit(kind, "hi");
    assert_eq!(shell.last_block().2, vec!["hello  there"]);
    let reported = metadata(&markers).unwrap();
    assert!(
        reported
            .aliases
            .iter()
            .any(|(name, value)| name == "hi" && value == "echo 'hello  there'")
    );
    save(
        &FileAliasFs,
        &home,
        Some("hi"),
        Alias::new("hey", "echo changed", None),
    )
    .unwrap();
    check_submission(shell, kind, "hey", &["changed"], 0);
    assert_eq!(alias_of(shell, "hi"), None);
    check_submission(shell, kind, "test -z lastword", &[], 1);
    save(&FileAliasFs, &home, None, Alias::new("ll", "ls -la", None)).unwrap();
    check_submission(shell, kind, "echo \"$? $_\"", &["1 lastword"], 0);
    delete(&FileAliasFs, &home, "hey").unwrap();
    let (_, code, _) = {
        shell.submit(kind, "hey");
        shell.last_block()
    };
    assert_eq!(code, Some(127));
    assert_eq!(alias_of(shell, "hey"), None);
    assert_eq!(alias_of(shell, "ll").as_deref(), Some("ls -la"));
    let file = home.join(".config/rustle/aliases.sh");
    fs::write(&file, "alias broken='never closed\n").unwrap();
    let markers = shell.submit(kind, "echo still two");
    let starts = kinds(&markers);
    assert_eq!(
        starts
            .iter()
            .filter(|kind| **kind == MarkerKind::CommandStart)
            .count(),
        1
    );
    {
        let terminal = shell.terminal.lock();
        let blocks = terminal.blocks();
        let [.., command, notice] = blocks else {
            panic!("expected the command and the notice");
        };
        assert_eq!(command.info.command, "echo still two");
        let output: Vec<String> = command
            .lines
            .iter()
            .map(|line| line.text().to_string())
            .collect();
        assert_eq!(output, ["still two"]);
        assert!(notice.info.command.is_empty());
        assert!(
            notice
                .lines
                .iter()
                .any(|line| line.text().contains("aliases.sh"))
        );
    }
    check_submission(shell, kind, "echo again", &["again"], 0);
    fs::remove_file(&file).unwrap();
    check_submission(shell, kind, "echo gone", &["gone"], 0);
    assert_eq!(alias_of(shell, "ll"), None);
    assert_eq!(alias_of(shell, "keep").as_deref(), Some("echo rc-keep"));
    check_submission(
        shell,
        kind,
        "printf '<%s|%s>\\n' \"${RUSTLE_ALIASES-gone}\" \"$(env | grep -c RUSTLE_)\"",
        &["<gone|0>"],
        0,
    );
}

const RC_ALIASES: &str = "alias gs='echo rc-gs'\nalias keep='echo rc-keep'\n";
const RUSTLE_ALIASES: &str = "# Rustle aliases.\n\n# Short status\nalias gs='echo rustle-gs'\n";

#[test]
fn zsh_loads_rustle_aliases_and_reloads_them_before_each_submission() {
    let files = [
        ("home/.zshrc", RC_ALIASES),
        ("home/.config/rustle/aliases.sh", RUSTLE_ALIASES),
    ];
    let mut options = Options::new("/bin/zsh");
    options.files = &files;
    options.blocks = true;
    options.aliases = true;
    let mut shell = Shell::start(options);
    check_aliases(&mut shell, ShellKind::Zsh);
}

#[test]
fn bash_loads_rustle_aliases_and_reloads_them_before_each_submission() {
    let files = [
        ("home/.bash_profile", RC_ALIASES),
        ("home/.config/rustle/aliases.sh", RUSTLE_ALIASES),
    ];
    let mut options = Options::new("/bin/bash");
    options.files = &files;
    options.blocks = true;
    options.aliases = true;
    let mut shell = Shell::start(options);
    check_aliases(&mut shell, ShellKind::Bash);
}
