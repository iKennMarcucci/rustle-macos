use crate::model::Policy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Suspend,
    Continue,
    Terminate,
    Kill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Spawned,
    SpawnFailed(String),
    StepExited(i32),
    Pause,
    Resume,
    Stop,
    GraceElapsed,
    RetryDelayElapsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Ok,
    Failed,
    Stopped,
    NotRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepResult {
    pub step: usize,
    pub attempt: u8,
    pub exit: Option<i32>,
    pub state: StepState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    CompletedWithFailures,
    Failed { step: usize },
    Stopped { step: usize },
    CouldNotStart { step: usize, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Spawn { step: usize, attempt: u8 },
    Signal(Signal),
    ArmGrace,
    ArmRetryDelay,
    RecordStep(StepResult),
    Finish(Outcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    Run,
    Pause,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Starting {
        step: usize,
        attempt: u8,
        then: After,
    },
    Running {
        step: usize,
        attempt: u8,
    },
    Paused {
        step: usize,
        attempt: u8,
    },
    WaitingRetry {
        step: usize,
        attempt: u8,
    },
    PausedBetween {
        step: usize,
        attempt: u8,
    },
    Stopping {
        step: usize,
        attempt: u8,
        forced: bool,
    },
    Finished(Outcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    policies: Vec<Policy>,
    state: State,
    failures: bool,
}

impl Run {
    /// Starts a run: asks for the first step to be spawned.
    ///
    /// # Arguments
    /// * `policies` - What to do when each step fails, in step order.
    ///
    /// # Returns
    /// The run and the effects to carry out.
    pub fn new(policies: Vec<Policy>) -> (Self, Vec<Effect>) {
        let mut run = Self {
            policies,
            state: State::Finished(Outcome::Succeeded),
            failures: false,
        };
        let mut effects = Vec::new();
        run.advance(0, false, &mut effects);
        (run, effects)
    }

    /// Returns where the run is.
    ///
    /// # Returns
    /// The state.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Returns how many steps the run has.
    ///
    /// # Returns
    /// The step count.
    pub fn steps(&self) -> usize {
        self.policies.len()
    }

    /// Returns how the run ended.
    ///
    /// # Returns
    /// The outcome, or `None` while it goes on.
    pub fn outcome(&self) -> Option<&Outcome> {
        match &self.state {
            State::Finished(outcome) => Some(outcome),
            _ => None,
        }
    }

    /// Tells whether a step process may be alive.
    ///
    /// # Returns
    /// True from the spawn request until the step's exit is handled.
    pub fn has_process(&self) -> bool {
        matches!(
            self.state,
            State::Starting { .. }
                | State::Running { .. }
                | State::Paused { .. }
                | State::Stopping { .. }
        )
    }

    /// Applies an event.
    ///
    /// # Arguments
    /// * `event` - What happened.
    ///
    /// # Returns
    /// The effects to carry out, in order; none when the event does not apply.
    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        match (self.state.clone(), event) {
            (
                State::Starting {
                    step,
                    attempt,
                    then,
                },
                Event::Spawned,
            ) => match then {
                After::Run => self.state = State::Running { step, attempt },
                After::Pause => {
                    effects.push(Effect::Signal(Signal::Suspend));
                    self.state = State::Paused { step, attempt };
                }
                After::Stop => self.terminate(step, attempt, &mut effects),
            },
            (State::Starting { step, attempt, .. }, Event::SpawnFailed(reason)) => {
                record(&mut effects, step, attempt, None, StepState::Failed);
                self.not_run_from(step + 1, &mut effects);
                self.finish(Outcome::CouldNotStart { step, reason }, &mut effects);
            }
            (
                State::Starting {
                    step,
                    attempt,
                    then: After::Run,
                },
                Event::Pause,
            ) => {
                self.state = State::Starting {
                    step,
                    attempt,
                    then: After::Pause,
                };
            }
            (
                State::Starting {
                    step,
                    attempt,
                    then: After::Pause,
                },
                Event::Resume,
            ) => {
                self.state = State::Starting {
                    step,
                    attempt,
                    then: After::Run,
                };
            }
            (State::Starting { step, attempt, .. }, Event::Stop) => {
                self.state = State::Starting {
                    step,
                    attempt,
                    then: After::Stop,
                };
            }
            (State::Running { step, attempt }, Event::StepExited(code)) => {
                self.exited(step, attempt, code, false, &mut effects);
            }
            (State::Paused { step, attempt }, Event::StepExited(code)) => {
                self.exited(step, attempt, code, true, &mut effects);
            }
            (State::Running { step, attempt }, Event::Pause) => {
                effects.push(Effect::Signal(Signal::Suspend));
                self.state = State::Paused { step, attempt };
            }
            (State::Paused { step, attempt }, Event::Resume) => {
                effects.push(Effect::Signal(Signal::Continue));
                self.state = State::Running { step, attempt };
            }
            (State::Running { step, attempt } | State::Paused { step, attempt }, Event::Stop) => {
                self.terminate(step, attempt, &mut effects);
            }
            (State::WaitingRetry { step, attempt }, Event::RetryDelayElapsed)
            | (State::PausedBetween { step, attempt }, Event::Resume) => {
                self.spawn(step, attempt, &mut effects);
            }
            (State::WaitingRetry { step, attempt }, Event::Pause) => {
                self.state = State::PausedBetween { step, attempt };
            }
            (
                State::WaitingRetry { step, attempt } | State::PausedBetween { step, attempt },
                Event::Stop,
            ) => {
                let first_not_run = if attempt == 0 { step } else { step + 1 };
                self.not_run_from(first_not_run, &mut effects);
                self.finish(Outcome::Stopped { step }, &mut effects);
            }
            (
                State::Stopping {
                    step,
                    attempt,
                    forced: false,
                },
                Event::GraceElapsed,
            ) => {
                effects.push(Effect::Signal(Signal::Kill));
                self.state = State::Stopping {
                    step,
                    attempt,
                    forced: true,
                };
            }
            (State::Stopping { step, attempt, .. }, Event::StepExited(code)) => {
                record(&mut effects, step, attempt, Some(code), StepState::Stopped);
                self.not_run_from(step + 1, &mut effects);
                self.finish(Outcome::Stopped { step }, &mut effects);
            }
            _ => {}
        }
        effects
    }

    /// Handles the end of a step attempt by its policy.
    ///
    /// # Arguments
    /// * `step` - The step.
    /// * `attempt` - The attempt, 0 for the first.
    /// * `code` - The exit status, `128 + n` when killed by signal `n`.
    /// * `paused` - Keeps the run paused instead of starting what comes next.
    /// * `effects` - Receives the effects.
    fn exited(
        &mut self,
        step: usize,
        attempt: u8,
        code: i32,
        paused: bool,
        effects: &mut Vec<Effect>,
    ) {
        if code == 0 {
            record(effects, step, attempt, Some(code), StepState::Ok);
            self.advance(step + 1, paused, effects);
            return;
        }
        record(effects, step, attempt, Some(code), StepState::Failed);
        match self.policies.get(step).copied().unwrap_or_default() {
            Policy::Continue => {
                self.failures = true;
                self.advance(step + 1, paused, effects);
            }
            Policy::Retry(retries) if attempt < retries => {
                if paused {
                    self.state = State::PausedBetween {
                        step,
                        attempt: attempt + 1,
                    };
                } else {
                    effects.push(Effect::ArmRetryDelay);
                    self.state = State::WaitingRetry {
                        step,
                        attempt: attempt + 1,
                    };
                }
            }
            Policy::Stop | Policy::Retry(_) => {
                self.not_run_from(step + 1, effects);
                self.finish(Outcome::Failed { step }, effects);
            }
        }
    }

    /// Moves on to a step, or finishes after the last one.
    ///
    /// # Arguments
    /// * `step` - The next step.
    /// * `paused` - Waits for a resume instead of spawning it.
    /// * `effects` - Receives the effects.
    fn advance(&mut self, step: usize, paused: bool, effects: &mut Vec<Effect>) {
        if step >= self.policies.len() {
            let outcome = if self.failures {
                Outcome::CompletedWithFailures
            } else {
                Outcome::Succeeded
            };
            self.finish(outcome, effects);
        } else if paused {
            self.state = State::PausedBetween { step, attempt: 0 };
        } else {
            self.spawn(step, 0, effects);
        }
    }

    /// Asks for a step attempt to be spawned.
    ///
    /// # Arguments
    /// * `step` - The step.
    /// * `attempt` - The attempt.
    /// * `effects` - Receives the effects.
    fn spawn(&mut self, step: usize, attempt: u8, effects: &mut Vec<Effect>) {
        effects.push(Effect::Spawn { step, attempt });
        self.state = State::Starting {
            step,
            attempt,
            then: After::Run,
        };
    }

    /// Asks the live step to end: terminate, continue it so it can die, and arm the grace timer.
    ///
    /// # Arguments
    /// * `step` - The step.
    /// * `attempt` - The attempt.
    /// * `effects` - Receives the effects.
    fn terminate(&mut self, step: usize, attempt: u8, effects: &mut Vec<Effect>) {
        effects.push(Effect::Signal(Signal::Terminate));
        effects.push(Effect::Signal(Signal::Continue));
        effects.push(Effect::ArmGrace);
        self.state = State::Stopping {
            step,
            attempt,
            forced: false,
        };
    }

    /// Records every step from one on as not run.
    ///
    /// # Arguments
    /// * `first` - The first step not run.
    /// * `effects` - Receives the effects.
    fn not_run_from(&self, first: usize, effects: &mut Vec<Effect>) {
        for step in first..self.policies.len() {
            record(effects, step, 0, None, StepState::NotRun);
        }
    }

    /// Ends the run.
    ///
    /// # Arguments
    /// * `outcome` - How it ended.
    /// * `effects` - Receives the effects.
    fn finish(&mut self, outcome: Outcome, effects: &mut Vec<Effect>) {
        effects.push(Effect::Finish(outcome.clone()));
        self.state = State::Finished(outcome);
    }
}

/// Adds a step result to the effects.
///
/// # Arguments
/// * `effects` - Receives the effect.
/// * `step` - The step.
/// * `attempt` - The attempt.
/// * `exit` - The exit status, if the step ran.
/// * `state` - How it ended.
fn record(
    effects: &mut Vec<Effect>,
    step: usize,
    attempt: u8,
    exit: Option<i32>,
    state: StepState,
) {
    effects.push(Effect::RecordStep(StepResult {
        step,
        attempt,
        exit,
        state,
    }));
}
