#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use rustle_jobs::{
    After, Effect, Event, Outcome, Policy, Run, Signal, State, StepResult, StepState,
};

fn spawn(step: usize, attempt: u8) -> Effect {
    Effect::Spawn { step, attempt }
}

fn record(step: usize, attempt: u8, exit: Option<i32>, state: StepState) -> Effect {
    Effect::RecordStep(StepResult {
        step,
        attempt,
        exit,
        state,
    })
}

fn started(policies: &[Policy]) -> Run {
    let (mut run, effects) = Run::new(policies.to_vec());
    assert_eq!(effects, vec![spawn(0, 0)]);
    assert!(run.handle(Event::Spawned).is_empty());
    run
}

const STOP_SIGNALS: [Effect; 3] = [
    Effect::Signal(Signal::Terminate),
    Effect::Signal(Signal::Continue),
    Effect::ArmGrace,
];

#[test]
fn steps_run_in_order_and_the_run_succeeds() {
    let mut run = started(&[Policy::Stop, Policy::Stop]);
    assert_eq!(
        run.state(),
        &State::Running {
            step: 0,
            attempt: 0
        }
    );
    assert_eq!(
        run.handle(Event::StepExited(0)),
        vec![record(0, 0, Some(0), StepState::Ok), spawn(1, 0)]
    );
    run.handle(Event::Spawned);
    assert_eq!(
        run.handle(Event::StepExited(0)),
        vec![
            record(1, 0, Some(0), StepState::Ok),
            Effect::Finish(Outcome::Succeeded)
        ]
    );
    assert_eq!(run.outcome(), Some(&Outcome::Succeeded));
    assert!(!run.has_process());
}

#[test]
fn a_failing_step_under_stop_fails_the_run_and_skips_the_rest() {
    let mut run = started(&[Policy::Stop, Policy::Stop, Policy::Stop]);
    assert_eq!(
        run.handle(Event::StepExited(2)),
        vec![
            record(0, 0, Some(2), StepState::Failed),
            record(1, 0, None, StepState::NotRun),
            record(2, 0, None, StepState::NotRun),
            Effect::Finish(Outcome::Failed { step: 0 }),
        ]
    );
}

#[test]
fn a_step_killed_by_a_signal_counts_as_a_failure() {
    let mut run = started(&[Policy::Stop]);
    assert_eq!(
        run.handle(Event::StepExited(128 + 9)),
        vec![
            record(0, 0, Some(137), StepState::Failed),
            Effect::Finish(Outcome::Failed { step: 0 }),
        ]
    );
}

#[test]
fn continue_moves_on_and_the_run_completes_with_failures() {
    let mut run = started(&[Policy::Continue, Policy::Stop]);
    assert_eq!(
        run.handle(Event::StepExited(1)),
        vec![record(0, 0, Some(1), StepState::Failed), spawn(1, 0)]
    );
    run.handle(Event::Spawned);
    assert_eq!(
        run.handle(Event::StepExited(0)),
        vec![
            record(1, 0, Some(0), StepState::Ok),
            Effect::Finish(Outcome::CompletedWithFailures),
        ]
    );
}

#[test]
fn retry_waits_runs_the_step_again_and_fails_once_retries_are_spent() {
    let mut run = started(&[Policy::Retry(2), Policy::Stop]);
    assert_eq!(
        run.handle(Event::StepExited(1)),
        vec![
            record(0, 0, Some(1), StepState::Failed),
            Effect::ArmRetryDelay
        ]
    );
    assert_eq!(
        run.state(),
        &State::WaitingRetry {
            step: 0,
            attempt: 1
        }
    );
    assert_eq!(run.handle(Event::RetryDelayElapsed), vec![spawn(0, 1)]);
    run.handle(Event::Spawned);
    run.handle(Event::StepExited(1));
    assert_eq!(run.handle(Event::RetryDelayElapsed), vec![spawn(0, 2)]);
    run.handle(Event::Spawned);
    assert_eq!(
        run.handle(Event::StepExited(1)),
        vec![
            record(0, 2, Some(1), StepState::Failed),
            record(1, 0, None, StepState::NotRun),
            Effect::Finish(Outcome::Failed { step: 0 }),
        ]
    );
}

#[test]
fn a_retry_that_succeeds_moves_on() {
    let mut run = started(&[Policy::Retry(3), Policy::Stop]);
    run.handle(Event::StepExited(1));
    run.handle(Event::RetryDelayElapsed);
    run.handle(Event::Spawned);
    assert_eq!(
        run.handle(Event::StepExited(0)),
        vec![record(0, 1, Some(0), StepState::Ok), spawn(1, 0)]
    );
}

#[test]
fn pause_suspends_the_step_and_resume_continues_it() {
    let mut run = started(&[Policy::Stop]);
    assert_eq!(
        run.handle(Event::Pause),
        vec![Effect::Signal(Signal::Suspend)]
    );
    assert_eq!(
        run.state(),
        &State::Paused {
            step: 0,
            attempt: 0
        }
    );
    assert!(run.handle(Event::Pause).is_empty());
    assert_eq!(
        run.handle(Event::Resume),
        vec![Effect::Signal(Signal::Continue)]
    );
    assert_eq!(
        run.state(),
        &State::Running {
            step: 0,
            attempt: 0
        }
    );
    assert!(run.handle(Event::Resume).is_empty());
}

#[test]
fn pause_while_waiting_for_a_retry_holds_the_retry_until_resume() {
    let mut run = started(&[Policy::Retry(1)]);
    run.handle(Event::StepExited(3));
    assert!(run.handle(Event::Pause).is_empty());
    assert_eq!(
        run.state(),
        &State::PausedBetween {
            step: 0,
            attempt: 1
        }
    );
    assert!(run.handle(Event::RetryDelayElapsed).is_empty());
    assert_eq!(run.handle(Event::Resume), vec![spawn(0, 1)]);
}

#[test]
fn a_step_that_exits_while_paused_leaves_the_run_paused_between_steps() {
    let mut run = started(&[Policy::Stop, Policy::Stop]);
    run.handle(Event::Pause);
    assert_eq!(
        run.handle(Event::StepExited(0)),
        vec![record(0, 0, Some(0), StepState::Ok)]
    );
    assert_eq!(
        run.state(),
        &State::PausedBetween {
            step: 1,
            attempt: 0
        }
    );
    assert_eq!(run.handle(Event::Resume), vec![spawn(1, 0)]);
}

#[test]
fn a_failure_while_paused_under_retry_waits_for_resume_without_a_timer() {
    let mut run = started(&[Policy::Retry(1)]);
    run.handle(Event::Pause);
    assert_eq!(
        run.handle(Event::StepExited(1)),
        vec![record(0, 0, Some(1), StepState::Failed)]
    );
    assert_eq!(
        run.state(),
        &State::PausedBetween {
            step: 0,
            attempt: 1
        }
    );
}

#[test]
fn the_last_step_exiting_while_paused_finishes_the_run() {
    let mut run = started(&[Policy::Stop]);
    run.handle(Event::Pause);
    assert_eq!(
        run.handle(Event::StepExited(0)),
        vec![
            record(0, 0, Some(0), StepState::Ok),
            Effect::Finish(Outcome::Succeeded)
        ]
    );
}

#[test]
fn stop_terminates_continues_and_arms_the_grace_then_kills() {
    let mut run = started(&[Policy::Stop, Policy::Stop]);
    assert_eq!(run.handle(Event::Stop), STOP_SIGNALS.to_vec());
    assert!(run.handle(Event::Stop).is_empty());
    assert!(run.handle(Event::Pause).is_empty());
    assert!(run.handle(Event::Resume).is_empty());
    assert_eq!(
        run.handle(Event::GraceElapsed),
        vec![Effect::Signal(Signal::Kill)]
    );
    assert!(run.handle(Event::GraceElapsed).is_empty());
    assert_eq!(
        run.handle(Event::StepExited(137)),
        vec![
            record(0, 0, Some(137), StepState::Stopped),
            record(1, 0, None, StepState::NotRun),
            Effect::Finish(Outcome::Stopped { step: 0 }),
        ]
    );
}

#[test]
fn stop_while_paused_ends_the_run() {
    let mut run = started(&[Policy::Stop]);
    run.handle(Event::Pause);
    assert_eq!(run.handle(Event::Stop), STOP_SIGNALS.to_vec());
    assert_eq!(
        run.handle(Event::StepExited(143)),
        vec![
            record(0, 0, Some(143), StepState::Stopped),
            Effect::Finish(Outcome::Stopped { step: 0 }),
        ]
    );
}

#[test]
fn an_exit_before_the_grace_needs_no_kill() {
    let mut run = started(&[Policy::Stop]);
    run.handle(Event::Stop);
    run.handle(Event::StepExited(143));
    assert!(run.handle(Event::GraceElapsed).is_empty());
    assert_eq!(run.outcome(), Some(&Outcome::Stopped { step: 0 }));
}

#[test]
fn stop_with_no_live_process_finishes_at_once() {
    let mut run = started(&[Policy::Retry(1), Policy::Stop]);
    run.handle(Event::StepExited(1));
    assert_eq!(
        run.handle(Event::Stop),
        vec![
            record(1, 0, None, StepState::NotRun),
            Effect::Finish(Outcome::Stopped { step: 0 }),
        ]
    );
    let mut paused = started(&[Policy::Stop, Policy::Stop]);
    paused.handle(Event::Pause);
    paused.handle(Event::StepExited(0));
    assert_eq!(
        paused.handle(Event::Stop),
        vec![
            record(1, 0, None, StepState::NotRun),
            Effect::Finish(Outcome::Stopped { step: 1 }),
        ]
    );
}

#[test]
fn requests_before_the_spawn_is_confirmed_apply_once_it_is() {
    let (mut run, _) = Run::new(vec![Policy::Stop]);
    assert!(run.handle(Event::Pause).is_empty());
    assert_eq!(
        run.state(),
        &State::Starting {
            step: 0,
            attempt: 0,
            then: After::Pause
        }
    );
    assert!(run.handle(Event::Resume).is_empty());
    assert!(run.handle(Event::Pause).is_empty());
    assert_eq!(
        run.handle(Event::Spawned),
        vec![Effect::Signal(Signal::Suspend)]
    );
    let (mut stopped, _) = Run::new(vec![Policy::Stop]);
    stopped.handle(Event::Stop);
    stopped.handle(Event::Pause);
    assert_eq!(stopped.handle(Event::Spawned), STOP_SIGNALS.to_vec());
    assert!(
        stopped
            .handle(Event::StepExited(0))
            .contains(&Effect::Finish(Outcome::Stopped { step: 0 }))
    );
}

#[test]
fn a_spawn_failure_ends_the_run_as_could_not_start() {
    let (mut run, _) = Run::new(vec![Policy::Continue, Policy::Stop]);
    assert_eq!(
        run.handle(Event::SpawnFailed("no such folder: /gone".to_string())),
        vec![
            record(0, 0, None, StepState::Failed),
            record(1, 0, None, StepState::NotRun),
            Effect::Finish(Outcome::CouldNotStart {
                step: 0,
                reason: "no such folder: /gone".to_string()
            }),
        ]
    );
}

#[test]
fn events_after_the_end_are_ignored() {
    let mut run = started(&[Policy::Stop]);
    run.handle(Event::StepExited(0));
    for event in [
        Event::Pause,
        Event::Resume,
        Event::Stop,
        Event::Spawned,
        Event::StepExited(1),
        Event::GraceElapsed,
        Event::RetryDelayElapsed,
        Event::SpawnFailed("x".to_string()),
    ] {
        assert!(run.handle(event).is_empty());
    }
    assert_eq!(run.outcome(), Some(&Outcome::Succeeded));
}

#[test]
fn events_that_do_not_apply_change_nothing() {
    let mut run = started(&[Policy::Stop]);
    for event in [
        Event::Spawned,
        Event::Resume,
        Event::GraceElapsed,
        Event::RetryDelayElapsed,
        Event::SpawnFailed("late".to_string()),
    ] {
        assert!(run.handle(event).is_empty());
        assert_eq!(
            run.state(),
            &State::Running {
                step: 0,
                attempt: 0
            }
        );
    }
}

#[test]
fn a_run_with_no_steps_succeeds_at_once() {
    let (run, effects) = Run::new(Vec::new());
    assert_eq!(effects, vec![Effect::Finish(Outcome::Succeeded)]);
    assert_eq!(run.steps(), 0);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn random_event(rng: &mut Rng) -> Event {
    match rng.below(10) {
        0 => Event::Spawned,
        1 => Event::SpawnFailed("x".to_string()),
        2 => Event::StepExited(0),
        3 => Event::StepExited(i32::try_from(rng.below(140)).unwrap()),
        4 => Event::Pause,
        5 => Event::Resume,
        6 => Event::Stop,
        7 => Event::GraceElapsed,
        8 => Event::RetryDelayElapsed,
        _ => Event::Spawned,
    }
}

#[test]
fn a_random_walk_keeps_every_invariant() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let steps = 1 + rng.below(5) as usize;
        let policies: Vec<Policy> = (0..steps)
            .map(|_| match rng.below(3) {
                0 => Policy::Stop,
                1 => Policy::Continue,
                _ => Policy::Retry(1 + u8::try_from(rng.below(3)).unwrap()),
            })
            .collect();
        let (mut run, mut effects) = Run::new(policies.clone());
        let mut spawned: Vec<(usize, u8)> = Vec::new();
        let mut recorded: BTreeMap<(usize, u8), usize> = BTreeMap::new();
        let mut finishes = 0;
        for round in 0..=200 {
            let live_before = run.has_process();
            let mut finished_seen = false;
            for effect in &effects {
                match effect {
                    Effect::Spawn { step, attempt } => {
                        assert!(!finished_seen && finishes == 0, "spawn after finish");
                        assert!(
                            spawned
                                .last()
                                .is_none_or(|last| recorded.contains_key(last)),
                            "spawn while a step is unrecorded"
                        );
                        spawned.push((*step, *attempt));
                    }
                    Effect::RecordStep(result) => {
                        *recorded.entry((result.step, result.attempt)).or_default() += 1;
                    }
                    Effect::Finish(_) => {
                        finishes += 1;
                        finished_seen = true;
                    }
                    Effect::Signal(_) => assert!(live_before, "signal with no process"),
                    Effect::ArmGrace | Effect::ArmRetryDelay => {}
                }
            }
            if run.outcome().is_some() || round == 200 {
                break;
            }
            effects = run.handle(random_event(&mut rng));
        }
        assert!(finishes <= 1);
        assert!(recorded.values().all(|count| *count == 1), "{recorded:?}");
        for attempt in &spawned {
            if run.outcome().is_some() || spawned.last() != Some(attempt) {
                assert!(recorded.contains_key(attempt), "{attempt:?} never recorded");
            }
        }
        if run.outcome().is_some() {
            assert_eq!(finishes, 1);
            for step in 0..steps {
                assert!(
                    recorded
                        .keys()
                        .any(|(recorded_step, _)| *recorded_step == step),
                    "step {step} has no result"
                );
            }
        }
    }
}
