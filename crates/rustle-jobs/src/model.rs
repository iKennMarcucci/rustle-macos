use std::cmp::Ordering;

use crate::ids::JobUid;
use crate::schedule::{Schedule, ScheduleError};
use crate::template::{self, ValueProblem};

pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_DESCRIPTION_CHARS: usize = 200;
pub const MAX_STEPS: usize = 50;
pub const MAX_COMMAND_BYTES: usize = 8192;
pub const MAX_ENV: usize = 50;
pub const MAX_CWD_BYTES: usize = 1024;
pub const MAX_RETRIES: u8 = 10;
pub const MAX_VARIABLE_NAME: usize = 64;

const RESERVED_ENV: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_"];
const RESERVED_ENV_PREFIX: &str = "RUSTLE_";
const LINE_BREAKS: [char; 3] = ['\n', '\r', '\0'];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub uid: JobUid,
    pub name: String,
    pub description: String,
    pub steps: Vec<Step>,
    pub variables: Vec<Variable>,
    pub env: Vec<EnvVar>,
    pub cwd: String,
    pub mode: Mode,
    pub schedule: Schedule,
    pub created_ms: i64,
    pub updated_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub command: String,
    pub policy: Policy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Policy {
    #[default]
    Stop,
    Continue,
    Retry(u8),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Variable {
    pub name: String,
    pub default: Option<String>,
    pub secret: bool,
    pub last: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Visible,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Description,
    Steps,
    Step(usize),
    Variable(usize),
    Environment,
    EnvName(usize),
    EnvValue(usize),
    Cwd,
    Schedule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NameEmpty,
    NameTooLong,
    NameMultiline,
    DescriptionTooLong,
    DescriptionMultiline,
    NoSteps,
    TooManySteps,
    CommandEmpty(usize),
    CommandTooLong(usize),
    CommandMultiline(usize),
    RetriesOutOfRange(usize),
    SecretInSingleQuotes(usize),
    DefaultTooLong(usize),
    DefaultMultiline(usize),
    TooManyEnv,
    EnvNameEmpty(usize),
    EnvNameInvalid(usize),
    EnvNameReserved(usize),
    EnvNameDuplicate(usize),
    EnvValueTooLong(usize),
    EnvValueMultiline(usize),
    CwdTooLong,
    CwdMultiline,
    CwdRelative,
    SecretInCwd,
    Schedule(ScheduleError),
    ScheduleNeedsDefault(usize),
    ScheduleWithSecret,
}

impl Step {
    /// Creates a step that stops the job when it fails.
    ///
    /// # Arguments
    /// * `command` - The one-line command.
    ///
    /// # Returns
    /// The step.
    pub fn new(command: &str) -> Self {
        Self {
            command: command.to_string(),
            policy: Policy::Stop,
        }
    }
}

impl Variable {
    /// Creates the settings of a variable that is asked for with no default.
    ///
    /// # Arguments
    /// * `name` - The placeholder name.
    ///
    /// # Returns
    /// The variable.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ..Self::default()
        }
    }
}

impl Problem {
    /// Tells which input of the form the problem belongs under.
    ///
    /// # Returns
    /// The field.
    pub fn field(&self) -> Field {
        match self {
            Problem::NameEmpty | Problem::NameTooLong | Problem::NameMultiline => Field::Name,
            Problem::DescriptionTooLong | Problem::DescriptionMultiline => Field::Description,
            Problem::NoSteps | Problem::TooManySteps => Field::Steps,
            Problem::CommandEmpty(step)
            | Problem::CommandTooLong(step)
            | Problem::CommandMultiline(step)
            | Problem::RetriesOutOfRange(step)
            | Problem::SecretInSingleQuotes(step) => Field::Step(*step),
            Problem::DefaultTooLong(variable)
            | Problem::DefaultMultiline(variable)
            | Problem::ScheduleNeedsDefault(variable) => Field::Variable(*variable),
            Problem::TooManyEnv => Field::Environment,
            Problem::EnvNameEmpty(env)
            | Problem::EnvNameInvalid(env)
            | Problem::EnvNameReserved(env)
            | Problem::EnvNameDuplicate(env) => Field::EnvName(*env),
            Problem::EnvValueTooLong(env) | Problem::EnvValueMultiline(env) => {
                Field::EnvValue(*env)
            }
            Problem::CwdTooLong
            | Problem::CwdMultiline
            | Problem::CwdRelative
            | Problem::SecretInCwd => Field::Cwd,
            Problem::Schedule(_) | Problem::ScheduleWithSecret => Field::Schedule,
        }
    }
}

impl Job {
    /// Lists the variables the job uses, with their settings, in first-appearance order.
    ///
    /// # Returns
    /// One variable per placeholder found in the steps, the environment values and the folder.
    pub fn variables(&self) -> Vec<Variable> {
        self.variable_names()
            .into_iter()
            .map(|name| {
                let mut variable = self
                    .variables
                    .iter()
                    .find(|variable| variable.name == name)
                    .cloned()
                    .unwrap_or_else(|| Variable::named(&name));
                if variable.secret {
                    variable.default = None;
                    variable.last = None;
                }
                variable
            })
            .collect()
    }

    /// Replaces the stored variable settings with the ones the job uses now.
    pub fn normalize_variables(&mut self) {
        self.variables = self.variables();
    }

    /// Finds every placeholder name the job uses.
    ///
    /// # Returns
    /// Distinct names in first-appearance order: steps, then environment values, then the folder.
    pub fn variable_names(&self) -> Vec<String> {
        let texts = self
            .steps
            .iter()
            .map(|step| step.command.as_str())
            .chain(self.env.iter().map(|env| env.value.as_str()))
            .chain(std::iter::once(self.cwd.as_str()));
        let mut names: Vec<String> = Vec::new();
        for name in texts.flat_map(template::placeholders) {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
        names
    }

    /// Lists what keeps the job from being saved.
    ///
    /// # Returns
    /// Every problem, in the order of the form's fields.
    pub fn problems(&self) -> Vec<Problem> {
        let variables = self.variables();
        let secret = |name: &str| {
            variables
                .iter()
                .any(|variable| variable.secret && variable.name == name)
        };
        let mut problems = Vec::new();
        problems.extend(self.name_problem());
        problems.extend(self.description_problem());
        problems.extend(self.step_problems(&secret));
        problems.extend(variable_problems(&variables));
        problems.extend(self.env_problems());
        problems.extend(self.cwd_problems(&secret));
        problems.extend(self.schedule_problems(&variables));
        problems
    }

    /// Checks the job's name.
    ///
    /// # Returns
    /// The problem, if any.
    fn name_problem(&self) -> Option<Problem> {
        if self.name.trim().is_empty() {
            Some(Problem::NameEmpty)
        } else if self.name.contains(LINE_BREAKS) {
            Some(Problem::NameMultiline)
        } else if self.name.chars().count() > MAX_NAME_CHARS {
            Some(Problem::NameTooLong)
        } else {
            None
        }
    }

    /// Checks the job's description.
    ///
    /// # Returns
    /// The problem, if any.
    fn description_problem(&self) -> Option<Problem> {
        if self.description.contains(LINE_BREAKS) {
            Some(Problem::DescriptionMultiline)
        } else if self.description.chars().count() > MAX_DESCRIPTION_CHARS {
            Some(Problem::DescriptionTooLong)
        } else {
            None
        }
    }

    /// Checks the step list and every step.
    ///
    /// # Arguments
    /// * `secret` - Tells whether a variable name is secret.
    ///
    /// # Returns
    /// The problems found.
    fn step_problems(&self, secret: &dyn Fn(&str) -> bool) -> Vec<Problem> {
        let mut problems = Vec::new();
        if self.steps.is_empty() {
            problems.push(Problem::NoSteps);
        } else if self.steps.len() > MAX_STEPS {
            problems.push(Problem::TooManySteps);
        }
        for (index, step) in self.steps.iter().enumerate() {
            if step.command.trim().is_empty() {
                problems.push(Problem::CommandEmpty(index));
            } else if step.command.contains(LINE_BREAKS) {
                problems.push(Problem::CommandMultiline(index));
            } else if step.command.len() > MAX_COMMAND_BYTES {
                problems.push(Problem::CommandTooLong(index));
            }
            if matches!(step.policy, Policy::Retry(count) if count == 0 || count > MAX_RETRIES) {
                problems.push(Problem::RetriesOutOfRange(index));
            }
            if template::single_quoted_placeholders(&step.command)
                .into_iter()
                .any(secret)
            {
                problems.push(Problem::SecretInSingleQuotes(index));
            }
        }
        problems
    }

    /// Checks the environment list.
    ///
    /// # Returns
    /// The problems found.
    fn env_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        if self.env.len() > MAX_ENV {
            problems.push(Problem::TooManyEnv);
        }
        for (index, env) in self.env.iter().enumerate() {
            if env.name.is_empty() {
                problems.push(Problem::EnvNameEmpty(index));
            } else if !is_name(&env.name) {
                problems.push(Problem::EnvNameInvalid(index));
            } else if RESERVED_ENV.contains(&env.name.as_str())
                || env.name.starts_with(RESERVED_ENV_PREFIX)
            {
                problems.push(Problem::EnvNameReserved(index));
            } else if self.env[..index]
                .iter()
                .any(|earlier| earlier.name == env.name)
            {
                problems.push(Problem::EnvNameDuplicate(index));
            }
            match template::value_problem(&env.value) {
                Some(ValueProblem::TooLong) => problems.push(Problem::EnvValueTooLong(index)),
                Some(ValueProblem::Multiline) => problems.push(Problem::EnvValueMultiline(index)),
                Some(ValueProblem::Empty) | None => {}
            }
        }
        problems
    }

    /// Checks the working folder.
    ///
    /// # Arguments
    /// * `secret` - Tells whether a variable name is secret.
    ///
    /// # Returns
    /// The problems found.
    fn cwd_problems(&self, secret: &dyn Fn(&str) -> bool) -> Vec<Problem> {
        let mut problems = Vec::new();
        if self.cwd.contains(LINE_BREAKS) {
            problems.push(Problem::CwdMultiline);
        } else if self.cwd.len() > MAX_CWD_BYTES {
            problems.push(Problem::CwdTooLong);
        } else if !cwd_may_be_absolute(&self.cwd) {
            problems.push(Problem::CwdRelative);
        }
        if template::placeholders(&self.cwd).into_iter().any(secret) {
            problems.push(Problem::SecretInCwd);
        }
        problems
    }

    /// Checks the schedule and what a scheduled run needs.
    ///
    /// # Arguments
    /// * `variables` - The job's variables.
    ///
    /// # Returns
    /// The problems found.
    fn schedule_problems(&self, variables: &[Variable]) -> Vec<Problem> {
        if !self.schedule.is_on() {
            return Vec::new();
        }
        let mut problems: Vec<Problem> = self
            .schedule
            .timing()
            .err()
            .map(Problem::Schedule)
            .into_iter()
            .collect();
        if variables.iter().any(|variable| variable.secret) {
            problems.push(Problem::ScheduleWithSecret);
        }
        problems.extend(
            variables
                .iter()
                .enumerate()
                .filter(|(_, variable)| {
                    !variable.secret && variable.default.as_deref().is_none_or(str::is_empty)
                })
                .map(|(index, _)| Problem::ScheduleNeedsDefault(index)),
        );
        problems
    }
}

/// Checks the defaults of the variables.
///
/// # Arguments
/// * `variables` - The job's variables.
///
/// # Returns
/// The problems found.
fn variable_problems(variables: &[Variable]) -> Vec<Problem> {
    variables
        .iter()
        .enumerate()
        .filter_map(|(index, variable)| {
            match template::value_problem(variable.default.as_deref()?) {
                Some(ValueProblem::TooLong) => Some(Problem::DefaultTooLong(index)),
                Some(ValueProblem::Multiline) => Some(Problem::DefaultMultiline(index)),
                Some(ValueProblem::Empty) | None => None,
            }
        })
        .collect()
}

/// Tells whether a folder can be absolute once its variables are filled in.
///
/// # Arguments
/// * `cwd` - The folder as typed.
///
/// # Returns
/// True for an empty folder, `~`, `~/…`, `/…` or a folder that starts with a placeholder.
fn cwd_may_be_absolute(cwd: &str) -> bool {
    cwd.is_empty()
        || cwd == "~"
        || cwd.starts_with("~/")
        || cwd.starts_with('/')
        || template::starts_with_placeholder(cwd)
}

/// Checks a variable or environment name: a letter or `_`, then letters, digits or `_`.
///
/// # Arguments
/// * `name` - The name.
///
/// # Returns
/// True when the name is valid and at most 64 bytes long.
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= MAX_VARIABLE_NAME
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Orders jobs as the list shows them.
///
/// # Arguments
/// * `a` - A job.
/// * `b` - Another job.
///
/// # Returns
/// By name ignoring case, then by creation time.
pub fn list_order(a: &Job, b: &Job) -> Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then(a.created_ms.cmp(&b.created_ms))
}
