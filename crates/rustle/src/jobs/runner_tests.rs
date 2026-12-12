#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use rustle_core::color::Rgba;
use rustle_jobs::{Outcome, Policy, ResolvedStep, State, StepRecord, StepState};
use rustle_pty::{group_alive, process_alive};
use rustle_term::{Block, Palette};

use super::runner::{DEFAULT_SIZE, RunHandle, RunNotice, RunSpec, Timings, block_title};

const SHELLS: [&str; 2] = ["/bin/zsh", "/bin/bash"];
const SECRET: &str = "QZXSECRETQZX";
const PATIENCE: Duration = Duration::from_secs(20);
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Lab(PathBuf);

impl Lab {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustle-runner-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(fs::canonicalize(&path).unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.file(name)).unwrap_or_default()
    }

    fn pid(&self, name: &str) -> i32 {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Ok(pid) = self.read(name).trim().parse() {
                return pid;
            }
            assert!(Instant::now() < deadline, "{name} never written");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn spec(&self, shell: &str, steps: &[(&str, Policy)]) -> RunSpec {
        let home = self.0.to_string_lossy().into_owned();
        RunSpec {
            steps: steps
                .iter()
                .map(|(command, policy)| ResolvedStep {
                    command: (*command).to_string(),
                    policy: *policy,
                })
                .collect(),
            shell: PathBuf::from(shell),
            cwd: self.0.clone(),
            env: [
                ("HOME", home.as_str()),
                ("ZDOTDIR", home.as_str()),
                ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
                ("TERM", "xterm-256color"),
                ("LANG", "en_US.UTF-8"),
                ("PWD", home.as_str()),
            ]
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
            aliases: self.file("aliases.sh"),
            notice: None,
            size: DEFAULT_SIZE,
            palette: palette(),
            timings: Timings {
                grace: Duration::from_millis(400),
                retry: Duration::from_millis(50),
                drain: Duration::from_millis(300),
            },
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn palette() -> Palette {
    Palette {
        ansi: [Rgba::from_hex(0x808080); 16],
        foreground: Rgba::from_hex(0xE8EAED),
        background: Rgba::from_hex(0x0A0C0F),
        cursor: Rgba::from_hex(0x1597C1),
        link: Rgba::from_hex(0x3DB6E0),
    }
}

struct Watch {
    handle: RunHandle,
    receiver: Receiver<RunNotice>,
    notices: Vec<RunNotice>,
}

impl Watch {
    fn start(spec: RunSpec) -> Self {
        let (sender, receiver) = mpsc::channel();
        let handle = RunHandle::start(
            spec,
            Box::new(move |notice| {
                sender.send(notice).ok();
            }),
        )
        .unwrap();
        Self {
            handle,
            receiver,
            notices: Vec::new(),
        }
    }

    fn wait(&mut self, wanted: impl Fn(&RunNotice) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let notice = self
                .receiver
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timed out; got {:?}", self.states()));
            let found = wanted(&notice);
            self.notices.push(notice);
            if found {
                return;
            }
        }
    }

    fn wait_state(&mut self, wanted: impl Fn(&State) -> bool) {
        self.wait(|notice| matches!(notice, RunNotice::Changed(state) if wanted(state)));
    }

    fn outcome(&mut self) -> Outcome {
        self.wait(|notice| matches!(notice, RunNotice::Finished(_)));
        match self.notices.last() {
            Some(RunNotice::Finished(outcome)) => outcome.clone(),
            _ => unreachable!(),
        }
    }

    fn states(&self) -> Vec<State> {
        self.notices
            .iter()
            .filter_map(|notice| match notice {
                RunNotice::Changed(state) => Some(state.clone()),
                _ => None,
            })
            .collect()
    }

    fn records(&self) -> Vec<(StepRecord, Option<Block>)> {
        self.notices
            .iter()
            .filter_map(|notice| match notice {
                RunNotice::Step { record, block } => Some((record.clone(), block.clone())),
                _ => None,
            })
            .collect()
    }

    fn blocks(&self) -> Vec<Block> {
        self.records()
            .into_iter()
            .filter_map(|(_, block)| block)
            .collect()
    }

    fn live_count(&self, prefix: &str) -> usize {
        self.handle
            .terminal()
            .lock()
            .live_lines()
            .iter()
            .filter(|line| line.starts_with(prefix))
            .count()
    }
}

fn lines(block: &Block) -> Vec<String> {
    block
        .lines
        .iter()
        .map(|line| line.text().to_string())
        .collect()
}

fn summary(watch: &Watch) -> Vec<(usize, u8, Option<i32>, StepState)> {
    watch
        .records()
        .iter()
        .map(|(record, _)| {
            let result = record.result;
            (result.step, result.attempt, result.exit, result.state)
        })
        .collect()
}

fn wait_until(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !check() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn running(step: usize) -> impl Fn(&State) -> bool {
    move |state| matches!(state, State::Running { step: current, .. } if *current == step)
}

#[test]
fn steps_run_in_order_each_in_its_own_block() {
    for shell in SHELLS {
        let lab = Lab::new();
        let mut watch = Watch::start(lab.spec(
            shell,
            &[
                ("echo one", Policy::Stop),
                ("echo two | tr a-z A-Z && echo and", Policy::Stop),
                ("printf 'three\\n'", Policy::Stop),
            ],
        ));
        assert_eq!(watch.outcome(), Outcome::Succeeded, "{shell}");
        let blocks = watch.blocks();
        let titles: Vec<&str> = blocks
            .iter()
            .map(|block| block.info.command.as_str())
            .collect();
        assert_eq!(
            titles,
            vec![
                "1/3 · echo one",
                "2/3 · echo two | tr a-z A-Z && echo and",
                "3/3 · printf 'three\\n'"
            ]
        );
        assert_eq!(lines(&blocks[0]), vec!["one"]);
        assert_eq!(lines(&blocks[1]), vec!["TWO", "and"]);
        assert_eq!(lines(&blocks[2]), vec!["three"]);
        assert!(blocks.iter().all(|block| block.info.exit == Some(0)));
        let records = watch.records();
        assert!(
            records
                .iter()
                .all(|(record, _)| record.started_ms.is_some() && record.duration_ms.is_some())
        );
        assert_eq!(records[1].0.command, "echo two | tr a-z A-Z && echo and");
        assert_eq!(watch.handle.terminal().lock().blocks().len(), 3);
    }
}

#[test]
fn rustle_aliases_run_as_commands_and_a_broken_alias_file_does_not_stop_steps() {
    for shell in SHELLS {
        let lab = Lab::new();
        fs::write(
            lab.file("aliases.sh"),
            "alias greet='echo hello from alias'\nalias quiet='true'\n",
        )
        .unwrap();
        let mut watch = Watch::start(lab.spec(
            shell,
            &[
                ("greet && greet", Policy::Stop),
                ("false", Policy::Continue),
            ],
        ));
        assert_eq!(watch.outcome(), Outcome::CompletedWithFailures, "{shell}");
        let blocks = watch.blocks();
        assert_eq!(
            lines(&blocks[0]),
            vec!["hello from alias", "hello from alias"],
            "{shell}"
        );
        assert_eq!(blocks[1].info.exit, Some(1));
        fs::write(
            lab.file("aliases.sh"),
            "alias broken='unterminated\nif then fi (\n",
        )
        .unwrap();
        let mut watch = Watch::start(lab.spec(shell, &[("echo still runs", Policy::Stop)]));
        assert_eq!(watch.outcome(), Outcome::Succeeded, "{shell}");
        assert_eq!(lines(&watch.blocks()[0]), vec!["still runs"], "{shell}");
    }
}

#[test]
fn environment_folder_and_secrets_reach_the_step_but_never_its_arguments() {
    for shell in SHELLS {
        let lab = Lab::new();
        let work = lab.file("work dir");
        fs::create_dir_all(&work).unwrap();
        let mut spec = lab.spec(
            shell,
            &[
                (
                    "echo \"$GREETING|$RUSTLE_JOB_STEP|${RUSTLE_JOB_COMMAND-unset}|${RUSTLE_JOB_ALIASES-unset}\"; pwd -P; sh -c 'echo child=${RUSTLE_JOB_COMMAND-unset}'",
                    Policy::Stop,
                ),
                (
                    "sleep 0.5 & sleep 0.1; ps -A -o pgid= -o args= | awk -v g=$$ '$1 == g' > ../args.txt; wait; echo ${#RUSTLE_SECRET_token}",
                    Policy::Stop,
                ),
            ],
        );
        spec.cwd = work.clone();
        spec.env.push(("GREETING".to_string(), "hola".to_string()));
        spec.env
            .push(("RUSTLE_SECRET_token".to_string(), SECRET.to_string()));
        let mut watch = Watch::start(spec);
        assert_eq!(watch.outcome(), Outcome::Succeeded, "{shell}");
        let blocks = watch.blocks();
        assert_eq!(
            lines(&blocks[0]),
            vec![
                "hola|1|unset|unset".to_string(),
                work.to_string_lossy().into_owned(),
                "child=unset".to_string(),
            ],
            "{shell}"
        );
        assert_eq!(blocks[0].info.cwd, work.to_string_lossy());
        assert_eq!(lines(&blocks[1]), vec![SECRET.len().to_string()]);
        let args = lab.read("args.txt");
        assert!(args.contains("sleep 0.5"), "{shell}: {args}");
        assert!(!args.contains(SECRET), "{shell}: {args}");
        assert!(!args.contains("RUSTLE_SECRET"), "{shell}: {args}");
    }
}

#[test]
fn pause_freezes_the_whole_group_and_resume_continues_it() {
    let lab = Lab::new();
    let mut watch = Watch::start(lab.spec(
        "/bin/zsh",
        &[(
            "sh -c 'i=0; while :; do i=$((i+1)); echo tick $i; sleep 0.05; done'",
            Policy::Stop,
        )],
    ));
    wait_until("ticks never started", || watch.live_count("tick") >= 2);
    watch.handle.pause();
    watch.wait_state(|state| matches!(state, State::Paused { .. }));
    thread::sleep(Duration::from_millis(150));
    let frozen = watch.live_count("tick");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(watch.live_count("tick"), frozen);
    watch.handle.resume();
    watch.wait_state(running(0));
    wait_until("ticks never resumed", || {
        watch.live_count("tick") > frozen + 2
    });
    watch.handle.stop();
    assert_eq!(watch.outcome(), Outcome::Stopped { step: 0 });
    assert_eq!(summary(&watch), vec![(0, 0, Some(143), StepState::Stopped)]);
}

#[test]
fn stopping_leaves_no_process_in_the_step_group() {
    for shell in SHELLS {
        let lab = Lab::new();
        let mut watch = Watch::start(lab.spec(
            shell,
            &[
                ("echo $$ > group; sleep 30 & sleep 30; wait", Policy::Stop),
                ("echo never", Policy::Stop),
            ],
        ));
        let group = lab.pid("group");
        assert!(group_alive(group));
        watch.handle.stop();
        assert_eq!(watch.outcome(), Outcome::Stopped { step: 0 }, "{shell}");
        assert!(
            !watch
                .states()
                .iter()
                .any(|state| matches!(state, State::Stopping { forced: true, .. })),
            "{shell}"
        );
        wait_until("group still alive after stop", || !group_alive(group));
        assert_eq!(
            summary(&watch),
            vec![
                (0, 0, Some(143), StepState::Stopped),
                (1, 0, None, StepState::NotRun)
            ],
            "{shell}"
        );
        assert_eq!(watch.blocks().len(), 1);
    }
}

#[test]
fn a_step_that_ignores_sigterm_is_killed_after_the_grace() {
    let lab = Lab::new();
    let mut watch = Watch::start(lab.spec(
        "/bin/zsh",
        &[("trap '' TERM; echo $$ > group; sleep 30", Policy::Stop)],
    ));
    let group = lab.pid("group");
    watch.wait_state(running(0));
    let started = Instant::now();
    watch.handle.stop();
    watch.wait_state(|state| matches!(state, State::Stopping { forced: false, .. }));
    assert_eq!(watch.outcome(), Outcome::Stopped { step: 0 });
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert!(
        watch
            .states()
            .iter()
            .any(|state| matches!(state, State::Stopping { forced: true, .. }))
    );
    assert_eq!(summary(&watch), vec![(0, 0, Some(137), StepState::Stopped)]);
    wait_until("group still alive after kill", || !group_alive(group));
}

#[test]
fn stopping_a_paused_run_ends_it() {
    let lab = Lab::new();
    let mut watch =
        Watch::start(lab.spec("/bin/bash", &[("echo $$ > group; sleep 30", Policy::Stop)]));
    let group = lab.pid("group");
    watch.wait_state(running(0));
    watch.handle.pause();
    watch.wait_state(|state| matches!(state, State::Paused { .. }));
    watch.handle.stop();
    assert_eq!(watch.outcome(), Outcome::Stopped { step: 0 });
    assert_eq!(summary(&watch), vec![(0, 0, Some(143), StepState::Stopped)]);
    wait_until("group still alive after stop", || !group_alive(group));
}

#[test]
fn exit_codes_follow_each_policy() {
    for shell in SHELLS {
        let lab = Lab::new();
        let mut watch = Watch::start(lab.spec(
            shell,
            &[
                ("echo before; exit 3", Policy::Stop),
                ("echo never", Policy::Stop),
            ],
        ));
        assert_eq!(watch.outcome(), Outcome::Failed { step: 0 }, "{shell}");
        assert_eq!(
            summary(&watch),
            vec![
                (0, 0, Some(3), StepState::Failed),
                (1, 0, None, StepState::NotRun)
            ]
        );
        assert_eq!(watch.records()[1].0.started_ms, None);
        let mut watch = Watch::start(lab.spec(
            shell,
            &[
                ("kill -9 $$", Policy::Continue),
                ("echo after", Policy::Stop),
            ],
        ));
        assert_eq!(watch.outcome(), Outcome::CompletedWithFailures, "{shell}");
        assert_eq!(
            summary(&watch),
            vec![
                (0, 0, Some(137), StepState::Failed),
                (1, 0, Some(0), StepState::Ok)
            ]
        );
        let counting = "n=$(cat count 2>/dev/null || echo 0); n=$((n+1)); echo $n > count; echo attempt $n; [ $n -ge 3 ]";
        let mut watch = Watch::start(lab.spec(shell, &[(counting, Policy::Retry(2))]));
        assert_eq!(watch.outcome(), Outcome::Succeeded, "{shell}");
        assert_eq!(
            summary(&watch),
            vec![
                (0, 0, Some(1), StepState::Failed),
                (0, 1, Some(1), StepState::Failed),
                (0, 2, Some(0), StepState::Ok)
            ]
        );
        let blocks = watch.blocks();
        assert_eq!(
            blocks
                .iter()
                .map(|block| (block.info.command.clone(), lines(block)))
                .collect::<Vec<_>>(),
            vec![
                (format!("1/1 · {counting}"), vec!["attempt 1".to_string()]),
                (
                    format!("1/1 · {counting} · retry 1/2"),
                    vec!["attempt 2".to_string()]
                ),
                (
                    format!("1/1 · {counting} · retry 2/2"),
                    vec!["attempt 3".to_string()]
                ),
            ]
        );
        fs::remove_file(lab.file("count")).unwrap();
        let mut watch = Watch::start(lab.spec(shell, &[(counting, Policy::Retry(1))]));
        assert_eq!(watch.outcome(), Outcome::Failed { step: 0 }, "{shell}");
        assert_eq!(watch.blocks().len(), 2);
    }
}

#[test]
fn modes_a_step_leaves_on_do_not_reach_the_next_one() {
    let lab = Lab::new();
    let mut watch = Watch::start(lab.spec(
        "/bin/zsh",
        &[
            (
                "printf 'kept\\n\\033[?1049h\\033[?1000h\\033[?2004h\\033[?1hfull screen'",
                Policy::Stop,
            ),
            ("sleep 0.5", Policy::Stop),
        ],
    ));
    watch.wait_state(running(1));
    let modes = watch.handle.terminal().lock().modes();
    assert!(!modes.alt_screen && !modes.bracketed_paste && !modes.app_cursor);
    assert_eq!(modes.mouse, Default::default());
    assert_eq!(watch.outcome(), Outcome::Succeeded);
    assert_eq!(lines(&watch.blocks()[0]), vec!["kept"]);
}

#[test]
fn background_children_end_with_the_step_unless_they_ignore_hangup() {
    for shell in SHELLS {
        let lab = Lab::new();
        let mut watch = Watch::start(lab.spec(
            shell,
            &[("sleep 30 & echo $! > child; echo done", Policy::Stop)],
        ));
        assert_eq!(watch.outcome(), Outcome::Succeeded, "{shell}");
        let child = lab.pid("child");
        wait_until("a plain background child survived the step", || {
            !process_alive(child)
        });
        let started = Instant::now();
        let mut watch = Watch::start(lab.spec(
            shell,
            &[(
                "(trap '' HUP; : > ready; exec sleep 30) & echo $! > stubborn; while [ ! -f ready ]; do sleep 0.02; done; echo done",
                Policy::Stop,
            )],
        ));
        assert_eq!(watch.outcome(), Outcome::Succeeded, "{shell}");
        assert!(started.elapsed() < Duration::from_secs(3), "{shell}");
        let stubborn = lab.pid("stubborn");
        assert!(process_alive(stubborn), "{shell}");
        std::process::Command::new("/bin/kill")
            .args(["-9", &stubborn.to_string()])
            .status()
            .unwrap();
        assert_eq!(lines(&watch.blocks()[0]), vec!["done"]);
    }
}

#[test]
fn a_missing_folder_or_shell_fails_the_run_with_a_message() {
    let lab = Lab::new();
    let mut spec = lab.spec(
        "/bin/zsh",
        &[("echo x", Policy::Stop), ("echo y", Policy::Stop)],
    );
    spec.cwd = lab.file("gone");
    let mut watch = Watch::start(spec);
    let Outcome::CouldNotStart { step: 0, reason } = watch.outcome() else {
        panic!("{:?}", watch.notices.last());
    };
    assert!(
        reason.contains("gone") && reason.contains("No such file"),
        "{reason}"
    );
    assert_eq!(
        summary(&watch),
        vec![
            (0, 0, None, StepState::Failed),
            (1, 0, None, StepState::NotRun)
        ]
    );
    assert_eq!(lines(&watch.blocks()[0]).concat(), reason);
    let mut spec = lab.spec("/nonexistent/zsh", &[("echo x", Policy::Stop)]);
    spec.cwd = lab.0.clone();
    let mut watch = Watch::start(spec);
    let Outcome::CouldNotStart { step: 0, reason } = watch.outcome() else {
        panic!("{:?}", watch.notices.last());
    };
    assert!(reason.starts_with("/nonexistent/zsh"), "{reason}");
}

#[test]
fn a_capture_notice_opens_the_first_block_only() {
    let lab = Lab::new();
    let mut spec = lab.spec(
        "/bin/zsh",
        &[("echo a", Policy::Stop), ("echo b", Policy::Stop)],
    );
    spec.notice = Some("Using Rustle's own environment".to_string());
    let mut watch = Watch::start(spec);
    assert_eq!(watch.outcome(), Outcome::Succeeded);
    let blocks = watch.blocks();
    assert_eq!(
        lines(&blocks[0]),
        vec!["Using Rustle's own environment", "a"]
    );
    assert_eq!(lines(&blocks[1]), vec!["b"]);
}

#[test]
fn input_and_resizes_reach_the_running_step() {
    let lab = Lab::new();
    let mut watch = Watch::start(lab.spec(
        "/bin/bash",
        &[(
            "stty size; read -r answer; echo \"got $answer\"; stty size",
            Policy::Stop,
        )],
    ));
    wait_until("no first size", || watch.live_count("32 120") == 1);
    let mut size = DEFAULT_SIZE;
    size.columns = 90;
    size.rows = 20;
    watch.handle.resize(size);
    thread::sleep(Duration::from_millis(100));
    watch.handle.write(b"yes\r".to_vec());
    assert_eq!(watch.outcome(), Outcome::Succeeded);
    let output = lines(&watch.blocks()[0]);
    assert_eq!(output.first().map(String::as_str), Some("32 120"));
    assert!(output.contains(&"got yes".to_string()), "{output:?}");
    assert_eq!(output.last().map(String::as_str), Some("20 90"));
}

#[test]
fn titles_number_steps_and_retries() {
    let steps = vec![
        ResolvedStep {
            command: "make".to_string(),
            policy: Policy::Retry(3),
        },
        ResolvedStep {
            command: "test".to_string(),
            policy: Policy::Stop,
        },
    ];
    assert_eq!(block_title(&steps, 0, 0), "1/2 · make");
    assert_eq!(block_title(&steps, 0, 2), "1/2 · make · retry 2/3");
    assert_eq!(block_title(&steps, 1, 0), "2/2 · test");
}

#[test]
fn every_attempt_is_recorded_once_with_its_own_block() {
    let lab = Lab::new();
    let mut watch = Watch::start(lab.spec(
        "/bin/zsh",
        &[("exit 2", Policy::Retry(1)), ("echo ok", Policy::Stop)],
    ));
    assert_eq!(watch.outcome(), Outcome::Failed { step: 0 });
    let records = watch.records();
    assert_eq!(records.len(), 3);
    assert!(records[0].1.is_some() && records[1].1.is_some() && records[2].1.is_none());
    assert_eq!(
        records[1].1.as_ref().map(|block| block.info.exit),
        Some(Some(2))
    );
    let finished = watch
        .notices
        .iter()
        .filter(|notice| matches!(notice, RunNotice::Finished(_)))
        .count();
    assert_eq!(finished, 1);
    assert!(Path::new(&lab.0).is_dir());
}
