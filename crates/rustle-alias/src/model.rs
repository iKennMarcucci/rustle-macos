use rustle_shell::RESERVED_WORDS;

pub const MAX_NAME: usize = 64;
pub const MAX_VALUE: usize = 4096;
pub const MAX_DESCRIPTION: usize = 200;

const NAME_SYMBOLS: &str = "_-.+:@,%";
const BAD_START: &str = "-+%";
const ZSH_RESERVED: &[&str] = &["foreach", "end", "repeat", "nocorrect"];
const SOURCE_COMMAND: &str = ".";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    pub value: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    EmptyName,
    NameTooLong,
    BadCharacter(char),
    BadStart(char),
    ReservedWord,
    Duplicate,
    EmptyValue,
    ValueTooLong,
    MultilineValue,
    DescriptionTooLong,
    MultilineDescription,
}

impl Alias {
    /// Creates an alias, trimming the description and dropping it when blank.
    ///
    /// # Arguments
    /// * `name` - The name typed at the prompt.
    /// * `value` - The command it stands for, kept as given.
    /// * `description` - An optional note.
    ///
    /// # Returns
    /// The alias.
    pub fn new(name: &str, value: &str, description: Option<&str>) -> Self {
        Self {
            name: name.to_string(),
            value: value.to_string(),
            description: description
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string),
        }
    }

    /// Lists what keeps the alias from being saved.
    ///
    /// # Returns
    /// The problems with the name, the command and the description, in that order.
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems: Vec<Problem> = name_problem(&self.name).into_iter().collect();
        problems.extend(value_problem(&self.value));
        problems.extend(self.description.as_deref().and_then(description_problem));
        problems
    }
}

/// Checks a name against the characters and words both zsh and bash accept as an alias at a prompt.
///
/// # Arguments
/// * `name` - The name.
///
/// # Returns
/// The first problem found, or `None` for a valid name.
pub fn name_problem(name: &str) -> Option<Problem> {
    let Some(first) = name.chars().next() else {
        return Some(Problem::EmptyName);
    };
    if name.len() > MAX_NAME {
        return Some(Problem::NameTooLong);
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !c.is_ascii_alphanumeric() && !NAME_SYMBOLS.contains(*c))
    {
        return Some(Problem::BadCharacter(bad));
    }
    if BAD_START.contains(first) {
        return Some(Problem::BadStart(first));
    }
    let reserved = RESERVED_WORDS.contains(&name) || ZSH_RESERVED.contains(&name);
    (reserved || name == SOURCE_COMMAND).then_some(Problem::ReservedWord)
}

/// Checks the command an alias stands for.
///
/// # Arguments
/// * `value` - The command.
///
/// # Returns
/// The problem, or `None` when it can be saved on one line.
pub fn value_problem(value: &str) -> Option<Problem> {
    if value.trim().is_empty() {
        Some(Problem::EmptyValue)
    } else if value.len() > MAX_VALUE {
        Some(Problem::ValueTooLong)
    } else if value.contains(['\n', '\r', '\0']) {
        Some(Problem::MultilineValue)
    } else {
        None
    }
}

/// Checks an alias description.
///
/// # Arguments
/// * `description` - The trimmed description.
///
/// # Returns
/// The problem, or `None` when it fits on one comment line.
pub fn description_problem(description: &str) -> Option<Problem> {
    if description.len() > MAX_DESCRIPTION {
        Some(Problem::DescriptionTooLong)
    } else if description.contains(['\n', '\r', '\0']) {
        Some(Problem::MultilineDescription)
    } else {
        None
    }
}
