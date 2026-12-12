use std::borrow::Cow;

use crate::model::{Job, Policy, is_name};

pub const MAX_VALUE_BYTES: usize = 4096;
pub const SECRET_PREFIX: &str = "RUSTLE_SECRET_";
pub const MASK: &str = "••••••";
pub const MIN_MASKED_CHARS: usize = 4;

const OPEN: &str = "{{";
const CLOSE: &str = "}}";
const ESCAPE: u8 = b'\\';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueProblem {
    Empty,
    TooLong,
    Multiline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub name: String,
    pub value: String,
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStep {
    pub command: String,
    pub policy: Policy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub steps: Vec<ResolvedStep>,
    pub env: Vec<(String, String)>,
    pub cwd: String,
    pub secrets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    Value { name: String, problem: ValueProblem },
    CwdRelative(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece<'a> {
    Text(&'a str),
    Placeholder(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
    Dollar,
}

/// Splits a text into literal text and placeholders, turning `\{{name}}` into the literal `{{name}}`.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// The pieces in order.
fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut search = 0;
    while let Some(offset) = text[search..].find(OPEN) {
        let open = search + offset;
        let Some(name) = name_at(&text[open + OPEN.len()..]) else {
            search = open + 1;
            continue;
        };
        let end = open + OPEN.len() + name.len() + CLOSE.len();
        if open > start && text.as_bytes()[open - 1] == ESCAPE {
            pieces.push(Piece::Text(&text[start..open - 1]));
            pieces.push(Piece::Text(&text[open..end]));
        } else {
            pieces.push(Piece::Text(&text[start..open]));
            pieces.push(Piece::Placeholder(name));
        }
        start = end;
        search = end;
    }
    pieces.push(Piece::Text(&text[start..]));
    pieces.retain(|piece| *piece != Piece::Text(""));
    pieces
}

/// Reads a placeholder name followed by `}}` at the start of a text.
///
/// # Arguments
/// * `rest` - The text after `{{`.
///
/// # Returns
/// The name, or `None` when no valid name is closed right after it.
fn name_at(rest: &str) -> Option<&str> {
    let length = rest
        .bytes()
        .position(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
        .unwrap_or(rest.len());
    let name = &rest[..length];
    (is_name(name) && rest[length..].starts_with(CLOSE)).then_some(name)
}

/// Finds the placeholders of a text.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// Their names in order, repeats included.
pub fn placeholders(text: &str) -> Vec<&str> {
    pieces(text)
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Placeholder(name) => Some(name),
            Piece::Text(_) => None,
        })
        .collect()
}

/// Tells whether a text starts with a placeholder.
///
/// # Arguments
/// * `text` - The text.
///
/// # Returns
/// True when its first piece is a placeholder.
pub fn starts_with_placeholder(text: &str) -> bool {
    matches!(pieces(text).first(), Some(Piece::Placeholder(_)))
}

/// Finds the placeholders a shell would see inside single quotes, where `$` does not expand.
///
/// # Arguments
/// * `command` - The command.
///
/// # Returns
/// Their names in order.
pub fn single_quoted_placeholders(command: &str) -> Vec<&str> {
    let mut quote = Quote::None;
    let mut escaped = false;
    let mut found = Vec::new();
    for piece in pieces(command) {
        match piece {
            Piece::Placeholder(name) => {
                if matches!(quote, Quote::Single | Quote::Dollar) {
                    found.push(name);
                }
                escaped = false;
            }
            Piece::Text(text) => {
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    quote = match (quote, c) {
                        (Quote::None | Quote::Double | Quote::Dollar, '\\') => {
                            escaped = true;
                            quote
                        }
                        (Quote::None, '\'') => Quote::Single,
                        (Quote::None, '"') => Quote::Double,
                        (Quote::None, '$') if chars.peek() == Some(&'\'') => {
                            chars.next();
                            Quote::Dollar
                        }
                        (Quote::Single | Quote::Dollar, '\'') | (Quote::Double, '"') => Quote::None,
                        _ => quote,
                    };
                }
            }
        }
    }
    found
}

/// Checks a value typed for a variable.
///
/// # Arguments
/// * `value` - The value.
///
/// # Returns
/// The problem, or `None` when it can be used.
pub fn value_problem(value: &str) -> Option<ValueProblem> {
    if value.is_empty() {
        Some(ValueProblem::Empty)
    } else if value.contains(['\n', '\r', '\0']) {
        Some(ValueProblem::Multiline)
    } else if value.len() > MAX_VALUE_BYTES {
        Some(ValueProblem::TooLong)
    } else {
        None
    }
}

/// Fills in a command: values as text, secrets as a reference to the environment variable that holds them.
///
/// # Arguments
/// * `text` - The command.
/// * `bindings` - The values.
///
/// # Returns
/// The command the shell runs.
///
/// # Errors
/// `Missing` with the first placeholder that has no value or an empty one.
pub fn render_command(text: &str, bindings: &[Binding]) -> Result<String, Missing> {
    render(text, bindings, true)
}

/// Fills in a text with every value as text, secrets included.
///
/// # Arguments
/// * `text` - An environment value or a folder.
/// * `bindings` - The values.
///
/// # Returns
/// The text.
///
/// # Errors
/// `Missing` with the first placeholder that has no value or an empty one.
pub fn render_value(text: &str, bindings: &[Binding]) -> Result<String, Missing> {
    render(text, bindings, false)
}

/// Fills in the placeholders of a text.
///
/// # Arguments
/// * `text` - The text.
/// * `bindings` - The values.
/// * `hide_secrets` - Writes secrets as `${RUSTLE_SECRET_name}` instead of their value.
///
/// # Returns
/// The text.
///
/// # Errors
/// `Missing` with the first placeholder that has no value or an empty one.
fn render(text: &str, bindings: &[Binding], hide_secrets: bool) -> Result<String, Missing> {
    let mut out = String::with_capacity(text.len());
    for piece in pieces(text) {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Placeholder(name) => {
                let binding = bindings
                    .iter()
                    .find(|binding| binding.name == name && !binding.value.is_empty())
                    .ok_or_else(|| Missing(name.to_string()))?;
                if binding.secret && hide_secrets {
                    out.push_str("${");
                    out.push_str(&secret_env(name));
                    out.push('}');
                } else {
                    out.push_str(&binding.value);
                }
            }
        }
    }
    Ok(out)
}

/// Names the environment variable that carries a secret to a step.
///
/// # Arguments
/// * `name` - The variable name.
///
/// # Returns
/// `RUSTLE_SECRET_` followed by the name.
pub fn secret_env(name: &str) -> String {
    format!("{SECRET_PREFIX}{name}")
}

/// Fills in a job with the values typed at play.
///
/// # Arguments
/// * `job` - The job.
/// * `values` - One value per variable name.
/// * `home` - The home folder, for an empty folder and `~`.
///
/// # Returns
/// The commands, the job's environment followed by the secrets, the folder and the secret values.
///
/// # Errors
/// Every variable whose value is missing or unusable, and a folder that is not absolute.
pub fn resolve(
    job: &Job,
    values: &[(String, String)],
    home: &str,
) -> Result<Resolved, Vec<ResolveError>> {
    let variables = job.variables();
    let mut errors = Vec::new();
    let mut bindings = Vec::new();
    for variable in &variables {
        let value = values
            .iter()
            .find(|(name, _)| *name == variable.name)
            .map_or("", |(_, value)| value.as_str());
        match value_problem(value) {
            Some(problem) => errors.push(ResolveError::Value {
                name: variable.name.clone(),
                problem,
            }),
            None => bindings.push(Binding {
                name: variable.name.clone(),
                value: value.to_string(),
                secret: variable.secret,
            }),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let rendered = || -> Result<Resolved, Missing> {
        let steps = job
            .steps
            .iter()
            .map(|step| {
                Ok(ResolvedStep {
                    command: render_command(&step.command, &bindings)?,
                    policy: step.policy,
                })
            })
            .collect::<Result<Vec<_>, Missing>>()?;
        let mut env = job
            .env
            .iter()
            .map(|env| Ok((env.name.clone(), render_value(&env.value, &bindings)?)))
            .collect::<Result<Vec<_>, Missing>>()?;
        let in_commands: Vec<&str> = job
            .steps
            .iter()
            .flat_map(|step| placeholders(&step.command))
            .collect();
        let secrets: Vec<&Binding> = bindings.iter().filter(|binding| binding.secret).collect();
        env.extend(
            secrets
                .iter()
                .filter(|binding| in_commands.contains(&binding.name.as_str()))
                .map(|binding| (secret_env(&binding.name), binding.value.clone())),
        );
        Ok(Resolved {
            steps,
            env,
            cwd: render_value(&job.cwd, &bindings)?,
            secrets: secrets
                .iter()
                .map(|binding| binding.value.clone())
                .collect(),
        })
    };
    let mut resolved = rendered().map_err(|Missing(name)| {
        vec![ResolveError::Value {
            name,
            problem: ValueProblem::Empty,
        }]
    })?;
    resolved.cwd = expand_home(&resolved.cwd, home)
        .ok_or_else(|| vec![ResolveError::CwdRelative(resolved.cwd.clone())])?;
    Ok(resolved)
}

/// Expands an empty folder, `~` and `~/…` against the home folder.
///
/// # Arguments
/// * `cwd` - The filled-in folder.
/// * `home` - The home folder.
///
/// # Returns
/// The absolute folder, or `None` when it is relative.
fn expand_home(cwd: &str, home: &str) -> Option<String> {
    if cwd.is_empty() || cwd == "~" {
        Some(home.to_string())
    } else if let Some(rest) = cwd.strip_prefix("~/") {
        Some(format!("{}/{rest}", home.trim_end_matches('/')))
    } else {
        cwd.starts_with('/').then(|| cwd.to_string())
    }
}

/// Replaces every secret value found in a text with `••••••`.
///
/// # Arguments
/// * `text` - A line of output.
/// * `secrets` - The run's secret values; those shorter than four characters are left alone.
///
/// # Returns
/// The text, borrowed when nothing was replaced.
pub fn mask_secrets<'a>(text: &'a str, secrets: &[String]) -> Cow<'a, str> {
    let mut longest_first: Vec<&String> = secrets
        .iter()
        .filter(|secret| secret.chars().count() >= MIN_MASKED_CHARS)
        .collect();
    longest_first.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut out = Cow::Borrowed(text);
    for secret in longest_first {
        if out.contains(secret.as_str()) {
            out = Cow::Owned(out.replace(secret.as_str(), MASK));
        }
    }
    out
}
