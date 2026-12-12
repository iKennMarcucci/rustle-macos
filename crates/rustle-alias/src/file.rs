use std::collections::HashMap;

use crate::model::{Alias, Problem, description_problem, name_problem, value_problem};

pub const HEADER: &str = "# Rustle aliases. Managed from the Alias tab; lines Rustle does not understand are kept as they are.";

const KEYWORD: &str = "alias";
const UNQUOTED_SYMBOLS: &str = "_-./:@%+,=";
const DOUBLE_QUOTE_ESCAPES: &str = "\"\\$`";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Original {
    comment: Option<String>,
    line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    alias: Alias,
    original: Option<Original>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Raw(String),
    Alias(Entry),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliasFile {
    lines: Vec<Line>,
}

impl AliasFile {
    /// Reads an alias file, keeping every line it does not manage exactly as written.
    ///
    /// # Arguments
    /// * `text` - The file's text.
    ///
    /// # Returns
    /// The file; the last definition of a name is the managed one.
    pub fn parse(text: &str) -> Self {
        let mut raw: Vec<&str> = text.split('\n').collect();
        if raw.last() == Some(&"") {
            raw.pop();
        }
        let header = header_length(&raw);
        let mut lines: Vec<Line> = Vec::with_capacity(raw.len());
        for (index, line) in raw.iter().enumerate() {
            let Some(mut alias) = parse_alias_line(line) else {
                lines.push(Line::Raw((*line).to_string()));
                continue;
            };
            let mut comment = None;
            if index > header
                && let Some(Line::Raw(above)) = lines.last()
                && let Some(description) = comment_text(above)
            {
                alias.description = Some(description);
                comment = Some(above.clone());
                lines.pop();
            }
            lines.push(Line::Alias(Entry {
                alias,
                original: Some(Original {
                    comment,
                    line: (*line).to_string(),
                }),
            }));
        }
        let mut file = Self { lines };
        file.demote_duplicates();
        file
    }

    /// Writes the file back, untouched entries byte for byte and changed ones in canonical form.
    ///
    /// # Returns
    /// The text, ending with a newline when it has any line.
    pub fn serialize(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            match line {
                Line::Raw(raw) => push_line(&mut text, raw),
                Line::Alias(Entry {
                    original: Some(original),
                    ..
                }) => {
                    if let Some(comment) = &original.comment {
                        push_line(&mut text, comment);
                    }
                    push_line(&mut text, &original.line);
                }
                Line::Alias(Entry {
                    alias,
                    original: None,
                }) => {
                    if let Some(description) = &alias.description {
                        push_line(&mut text, &format!("# {description}"));
                    }
                    push_line(&mut text, &alias_line(&alias.name, &alias.value));
                }
            }
        }
        text
    }

    /// Lists the managed aliases in file order.
    ///
    /// # Returns
    /// The aliases.
    pub fn aliases(&self) -> Vec<&Alias> {
        self.lines
            .iter()
            .filter_map(|line| match line {
                Line::Alias(entry) => Some(&entry.alias),
                Line::Raw(_) => None,
            })
            .collect()
    }

    /// Finds a managed alias.
    ///
    /// # Arguments
    /// * `name` - The alias name.
    ///
    /// # Returns
    /// The alias, or `None`.
    pub fn get(&self, name: &str) -> Option<&Alias> {
        self.aliases().into_iter().find(|alias| alias.name == name)
    }

    /// Adds an alias, or replaces one in place when `previous` names it (a rename keeps its position).
    ///
    /// # Arguments
    /// * `previous` - The name being edited, or `None` for a new alias.
    /// * `alias` - The alias to store.
    ///
    /// # Errors
    /// Returns every problem with the alias, including a name another managed alias already uses.
    pub fn upsert(&mut self, previous: Option<&str>, alias: Alias) -> Result<(), Vec<Problem>> {
        let mut problems = alias.problems();
        let taken = self
            .aliases()
            .iter()
            .any(|other| other.name == alias.name && Some(other.name.as_str()) != previous);
        if taken {
            problems.push(Problem::Duplicate);
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let entry = Entry {
            alias,
            original: None,
        };
        let existing = previous.and_then(|name| self.position(name));
        let index = match existing {
            Some(index) => {
                self.lines[index] = Line::Alias(entry);
                index
            }
            None => {
                if self.lines.is_empty() {
                    self.lines.push(Line::Raw(HEADER.to_string()));
                    self.lines.push(Line::Raw(String::new()));
                }
                self.lines.push(Line::Alias(entry));
                self.lines.len() - 1
            }
        };
        self.keep_apart(index);
        Ok(())
    }

    /// Removes a managed alias and its description.
    ///
    /// # Arguments
    /// * `name` - The alias name.
    ///
    /// # Returns
    /// True when it was there.
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(index) = self.position(name) else {
            return false;
        };
        self.lines.remove(index);
        self.keep_apart(index);
        true
    }

    /// Puts a blank line between a comment and an alias without a description, so the comment never becomes one.
    ///
    /// # Arguments
    /// * `index` - The line to check.
    fn keep_apart(&mut self, index: usize) {
        let bare = matches!(
            self.lines.get(index),
            Some(Line::Alias(entry)) if entry.alias.description.is_none()
        );
        let comment_above = index
            .checked_sub(1)
            .and_then(|above| self.lines.get(above))
            .is_some_and(|line| matches!(line, Line::Raw(text) if comment_text(text).is_some()));
        if bare && comment_above {
            self.lines.insert(index, Line::Raw(String::new()));
        }
    }

    /// Finds the line of a managed alias.
    ///
    /// # Arguments
    /// * `name` - The alias name.
    ///
    /// # Returns
    /// Its index in `lines`.
    fn position(&self, name: &str) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| matches!(line, Line::Alias(entry) if entry.alias.name == name))
    }

    /// Turns every definition of a name but the last back into plain lines.
    fn demote_duplicates(&mut self) {
        let mut last: HashMap<String, usize> = HashMap::new();
        for (index, line) in self.lines.iter().enumerate() {
            if let Line::Alias(entry) = line {
                last.insert(entry.alias.name.clone(), index);
            }
        }
        let lines = std::mem::take(&mut self.lines);
        for (index, line) in lines.into_iter().enumerate() {
            match line {
                Line::Alias(Entry {
                    alias,
                    original: Some(original),
                }) if last.get(&alias.name) != Some(&index) => {
                    self.lines.extend(original.comment.map(Line::Raw));
                    self.lines.push(Line::Raw(original.line));
                }
                other => self.lines.push(other),
            }
        }
    }
}

/// Writes an alias definition that zsh and bash read back as the same value.
///
/// # Arguments
/// * `name` - A valid alias name.
/// * `value` - The command.
///
/// # Returns
/// `alias name='value'`, with each `'` written as `'\''`.
pub fn alias_line(name: &str, value: &str) -> String {
    format!("{KEYWORD} {name}={}", single_quoted(value))
}

/// Quotes text so the shell reads it back unchanged.
///
/// # Arguments
/// * `text` - Any text.
///
/// # Returns
/// The text in single quotes.
pub fn single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Appends a line and its newline.
///
/// # Arguments
/// * `text` - The text being built.
/// * `line` - The line.
fn push_line(text: &mut String, line: &str) {
    text.push_str(line);
    text.push('\n');
}

/// Counts the lines of the leading comment block when a blank line closes it.
///
/// # Arguments
/// * `lines` - The file's lines.
///
/// # Returns
/// The header's length, 0 when the file has none.
fn header_length(lines: &[&str]) -> usize {
    let comments = lines
        .iter()
        .take_while(|line| line.starts_with('#'))
        .count();
    let closed = lines
        .get(comments)
        .is_some_and(|line| line.trim().is_empty());
    if comments > 0 && closed { comments } else { 0 }
}

/// Reads a description from a comment line.
///
/// # Arguments
/// * `line` - A line of the file.
///
/// # Returns
/// The trimmed text after `#`, or `None` when the line is not a usable comment.
fn comment_text(line: &str) -> Option<String> {
    let text = line.strip_prefix('#')?.trim();
    (!text.is_empty() && description_problem(text).is_none()).then(|| text.to_string())
}

/// Parses `alias name=value` when the shell would store exactly the text Rustle reads.
///
/// # Arguments
/// * `line` - A line of the file.
///
/// # Returns
/// The alias, or `None` for anything with options, expansions, several commands or unclosed quotes.
fn parse_alias_line(line: &str) -> Option<Alias> {
    let rest = line.trim_start_matches([' ', '\t']).strip_prefix(KEYWORD)?;
    let definition = rest.trim_start_matches([' ', '\t']);
    if definition.len() == rest.len() {
        return None;
    }
    let (name, word) = definition.split_once('=')?;
    if name_problem(name).is_some() {
        return None;
    }
    let (value, tail) = parse_word(word)?;
    if !tail.trim_matches([' ', '\t']).is_empty() || value_problem(&value).is_some() {
        return None;
    }
    Some(Alias::new(name, &value, None))
}

/// Reads one shell word made of quoted and plain pieces, refusing anything the shell would expand.
///
/// # Arguments
/// * `text` - The text right after `=`.
///
/// # Returns
/// The word's value and the text after it, or `None` when it cannot be read literally.
fn parse_word(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(at, c)) = chars.peek() {
        match c {
            ' ' | '\t' => return Some((value, &text[at..])),
            '\'' => {
                chars.next();
                loop {
                    match chars.next()? {
                        (_, '\'') => break,
                        (_, other) => value.push(other),
                    }
                }
            }
            '"' => {
                chars.next();
                loop {
                    match chars.next()? {
                        (_, '"') => break,
                        (_, '$' | '`') => return None,
                        (_, '\\') => {
                            let (_, next) = chars.next()?;
                            if !DOUBLE_QUOTE_ESCAPES.contains(next) {
                                value.push('\\');
                            }
                            value.push(next);
                        }
                        (_, other) => value.push(other),
                    }
                }
            }
            '$' if text[at..].starts_with("$'") => {
                chars.next();
                chars.next();
                loop {
                    match chars.next()? {
                        (_, '\'') => break,
                        (_, '\\') => match chars.next()? {
                            (_, escaped @ ('\\' | '\'' | '"')) => value.push(escaped),
                            (_, 't') => value.push('\t'),
                            _ => return None,
                        },
                        (_, other) => value.push(other),
                    }
                }
            }
            '\\' => {
                chars.next();
                let (_, next) = chars.next()?;
                value.push(next);
            }
            plain if plain.is_alphanumeric() || UNQUOTED_SYMBOLS.contains(plain) => {
                chars.next();
                value.push(plain);
            }
            _ => return None,
        }
    }
    Some((value, ""))
}
