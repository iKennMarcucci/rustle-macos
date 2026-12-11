mod commands;
mod generate;
mod walk;
mod words;

use std::cmp::Reverse;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use commands::{CommandEntry, Commands};
pub use generate::{MAKE_TARGETS, SSH_HOSTS};
pub use words::Quote;

use crate::specs::{Arg, Generator, Opt, Spec, Suggestion};
use walk::{Context, SpecContext};
use words::Word;

pub const MAX_ITEMS: usize = 50;
const DEFAULT_PRIORITY: u8 = 50;
const KNOWN_PRIORITY: u8 = 51;
const CURSOR_MARK: &str = "{cursor}";
const SPECIAL: &[char] = &[
    ' ', '\t', '\n', '\'', '"', '\\', '$', '`', '!', '&', ';', '|', '(', ')', '<', '>', '*', '?',
    '[', ']', '{', '}', '#', '~', '=', '%', '^',
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Subcommand,
    Value,
    Folder,
    File,
    Option,
    Alias,
    Function,
    Command,
    Builtin,
    Keyword,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub label: String,
    pub detail: Option<String>,
    pub insert: String,
    pub caret: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub range: Range<usize>,
    pub query: String,
    pub style: Option<Quote>,
    pub items: Vec<Item>,
    pub generators: Vec<Generator>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub folder: bool,
}

pub struct Request<'a> {
    pub text: &'a str,
    pub cursor: usize,
    pub cwd: &'a Path,
    pub home: &'a Path,
    pub comments: bool,
}

pub trait Sources {
    /// Returns the names the shell can run.
    ///
    /// # Returns
    /// The command set.
    fn commands(&self) -> &Commands;

    /// Returns the spec stored under a command name or `loadSpec` key.
    ///
    /// # Arguments
    /// * `key` - The name or key.
    ///
    /// # Returns
    /// The spec, or `None`.
    fn spec(&self, key: &str) -> Option<Arc<Spec>>;

    /// Returns a command's one-line description without loading its whole spec when possible.
    ///
    /// # Arguments
    /// * `name` - The command name.
    ///
    /// # Returns
    /// The description, or `None`.
    fn describe(&self, name: &str) -> Option<String> {
        self.spec(name).and_then(|spec| spec.description.clone())
    }

    /// Lists a folder.
    ///
    /// # Arguments
    /// * `folder` - An absolute folder.
    ///
    /// # Returns
    /// Its entries, empty when it cannot be read.
    fn files(&self, folder: &Path) -> Vec<FileEntry>;

    /// Returns the latest output of a generator run in the pane's folder.
    ///
    /// # Arguments
    /// * `script` - The generator's command line.
    ///
    /// # Returns
    /// The output, or `None` when it has not run yet.
    fn output(&self, _script: &[String]) -> Option<Arc<str>> {
        None
    }
}

struct Candidate {
    kind: Kind,
    names: Vec<String>,
    label: Option<String>,
    detail: Option<String>,
    insert: Option<String>,
    priority: u8,
    order: usize,
    suffix: &'static str,
    exact_case: bool,
}

impl Candidate {
    /// Builds a candidate matched and inserted by its names.
    ///
    /// # Arguments
    /// * `kind` - What it is.
    /// * `names` - Its names; the first is shown.
    /// * `detail` - Its description.
    /// * `suffix` - What follows it once accepted.
    ///
    /// # Returns
    /// The candidate with the default priority.
    fn new(kind: Kind, names: Vec<String>, detail: Option<String>, suffix: &'static str) -> Self {
        Self {
            kind,
            names,
            label: None,
            detail,
            insert: None,
            priority: DEFAULT_PRIORITY,
            order: 0,
            suffix,
            exact_case: false,
        }
    }
}

/// Computes the suggestions for the word under the cursor.
///
/// # Arguments
/// * `request` - The editor text, caret and the pane's folders.
/// * `sources` - Commands, specs and files.
///
/// # Returns
/// The replacement range and ranked items, or `None` inside a comment or a heredoc body.
pub fn complete(request: &Request<'_>, sources: &dyn Sources) -> Option<Completion> {
    let line = words::split(request.text, request.cursor, request.comments)?;
    let current = line.current;
    let mut range = current.range.clone();
    let mut query = current.text.clone();
    let mut generators = Vec::new();
    let candidates = match walk::context(&line.words, &current, sources) {
        Context::Command => command_candidates(&query, request, sources),
        Context::Files => path_candidates(&query, request, sources, false),
        Context::Spec(context) => {
            let mut found = Vec::new();
            if let Some((offset, option, value)) = inline_value(&context, request.text, &current) {
                range.start += offset;
                query = value;
                if let Some(arg) = option.args.first() {
                    let root = context.node.root();
                    found = value_candidates(arg, root, &query, request, sources, &mut generators);
                }
            } else {
                found = spec_candidates(&context, &query, request, sources, &mut generators);
            }
            found
        }
    };
    let items = rank(candidates, &query, current.quote);
    Some(Completion {
        range,
        query,
        style: current.quote,
        items,
        generators,
    })
}

/// Finds an `--option=value` word whose value is being typed.
///
/// # Arguments
/// * `context` - The spec context.
/// * `text` - The editor text.
/// * `current` - The word under the cursor.
///
/// # Returns
/// The byte offset of the value inside the word, the option and the typed value.
fn inline_value(context: &SpecContext, text: &str, current: &Word) -> Option<(usize, Opt, String)> {
    if !context.options_allowed || !current.text.starts_with('-') || context.pending.is_some() {
        return None;
    }
    let (name, value) = current.text.split_once('=')?;
    let option = context
        .node
        .spec()
        .options
        .iter()
        .chain(&context.options)
        .find(|option| option.names.iter().any(|known| known == name))?
        .clone();
    let raw = text.get(current.range.clone())?;
    let offset = raw.find('=')? + 1;
    Some((offset, option, value.to_string()))
}

/// Lists the commands that could start the word.
///
/// # Arguments
/// * `query` - The typed word.
/// * `request` - The request, for path-like words.
/// * `sources` - The command set.
///
/// # Returns
/// The candidates.
fn command_candidates(query: &str, request: &Request<'_>, sources: &dyn Sources) -> Vec<Candidate> {
    if query.contains('/') {
        return path_candidates(query, request, sources, false);
    }
    let lower = query.to_lowercase();
    sources
        .commands()
        .entries()
        .iter()
        .filter(|entry| entry.name.to_lowercase().starts_with(&lower))
        .map(|entry| {
            let described = match &entry.detail {
                None if entry.kind == Kind::Command => sources.describe(&entry.name),
                _ => None,
            };
            let known = described.is_some();
            let detail = described.or_else(|| entry.detail.clone());
            let mut candidate = Candidate::new(entry.kind, vec![entry.name.clone()], detail, " ");
            if known {
                candidate.priority = KNOWN_PRIORITY;
            }
            candidate
        })
        .collect()
}

/// Lists the subcommands, options and argument values a spec allows here.
///
/// # Arguments
/// * `context` - Where the walk ended.
/// * `query` - The typed word.
/// * `request` - The request, for paths.
/// * `sources` - Commands and files.
/// * `generators` - Collects the generators to run.
///
/// # Returns
/// The candidates.
fn spec_candidates(
    context: &SpecContext,
    query: &str,
    request: &Request<'_>,
    sources: &dyn Sources,
    generators: &mut Vec<Generator>,
) -> Vec<Candidate> {
    if let Some(arg) = &context.pending {
        return value_candidates(
            arg,
            context.node.root(),
            query,
            request,
            sources,
            generators,
        );
    }
    if context.options_allowed && query.starts_with('-') {
        return option_candidates(&context.options);
    }
    let spec = context.node.spec();
    let mut found = Vec::new();
    if context.subcommands {
        found.extend(
            spec.subcommands
                .iter()
                .filter(|sub| !sub.hidden)
                .map(|sub| {
                    let mut candidate = Candidate::new(
                        Kind::Subcommand,
                        sub.names.clone(),
                        sub.description.clone(),
                        " ",
                    );
                    candidate.priority = sub.priority.unwrap_or(DEFAULT_PRIORITY);
                    candidate.insert = sub.insert.clone();
                    candidate.exact_case = true;
                    candidate
                }),
        );
        if context.node.is_root() {
            found.extend(spec.additional.iter().filter_map(suggestion_candidate));
        }
    }
    if let Some(arg) = &context.arg {
        found.extend(value_candidates(
            arg,
            context.node.root(),
            query,
            request,
            sources,
            generators,
        ));
    }
    if found.is_empty() && context.options_allowed && query.is_empty() {
        return option_candidates(&context.options);
    }
    found
}

/// Turns options into candidates.
///
/// # Arguments
/// * `options` - The options still allowed.
///
/// # Returns
/// One candidate per option, shown with all its names.
fn option_candidates(options: &[Opt]) -> Vec<Candidate> {
    options
        .iter()
        .filter(|option| !option.hidden)
        .map(|option| {
            let separated = option.separator.is_some() && !option.args.is_empty();
            let mut candidate = Candidate::new(
                Kind::Option,
                option.names.clone(),
                option.description.clone(),
                if separated { "" } else { " " },
            );
            if separated {
                candidate.insert = option
                    .separator
                    .as_ref()
                    .map(|separator| format!("{}{separator}", option.names[0]));
            }
            candidate.label = Some(option.names.join(", "));
            candidate.priority = option.priority.unwrap_or(DEFAULT_PRIORITY);
            candidate.exact_case = true;
            candidate
        })
        .collect()
}

/// Turns a static suggestion into a candidate.
///
/// # Arguments
/// * `suggestion` - The suggestion.
///
/// # Returns
/// The candidate, or `None` when hidden.
fn suggestion_candidate(suggestion: &Suggestion) -> Option<Candidate> {
    if suggestion.hidden {
        return None;
    }
    let mut candidate = Candidate::new(
        Kind::Value,
        suggestion.names.clone(),
        suggestion.description.clone(),
        " ",
    );
    candidate.insert = suggestion.insert.clone();
    candidate.priority = suggestion.priority.unwrap_or(DEFAULT_PRIORITY);
    Some(candidate)
}

/// Lists the values an argument accepts.
///
/// # Arguments
/// * `arg` - The argument.
/// * `root` - The command's spec, for the generators Rustle provides itself.
/// * `query` - The typed value.
/// * `request` - The request, for paths.
/// * `sources` - Commands, files and generator output.
/// * `generators` - Collects the argument's runnable generators.
///
/// # Returns
/// The candidates.
fn value_candidates(
    arg: &Arg,
    root: &Spec,
    query: &str,
    request: &Request<'_>,
    sources: &dyn Sources,
    generators: &mut Vec<Generator>,
) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = arg
        .suggestions
        .iter()
        .filter_map(suggestion_candidate)
        .collect();
    if arg.command {
        found.extend(command_candidates(query, request, sources));
    }
    let mut templates = arg.templates;
    let builtin = generate::builtin(root, arg);
    for generator in arg.generators.iter().chain(&builtin) {
        templates.files |= generator.templates.files;
        templates.folders |= generator.templates.folders;
        if !generate::runnable(generator) {
            continue;
        }
        if let Some(output) = sources.output(&generator.script) {
            let values =
                generate::parse(generator, &output, arg.name.as_deref().unwrap_or_default());
            found.extend(values.into_iter().enumerate().map(|(order, value)| {
                let mut candidate =
                    Candidate::new(Kind::Value, vec![value.name], value.description, " ");
                candidate.order = order + 1;
                candidate
            }));
        }
        generators.push(generator.clone());
    }
    if templates.files || templates.folders {
        found.extend(path_candidates(query, request, sources, !templates.files));
    }
    found
}

/// Lists the files and folders that complete a path.
///
/// # Arguments
/// * `query` - The typed path.
/// * `request` - The pane's folders.
/// * `sources` - Lists folders.
/// * `folders_only` - Whether files are left out.
///
/// # Returns
/// The candidates, matched and inserted with the typed folder part.
fn path_candidates(
    query: &str,
    request: &Request<'_>,
    sources: &dyn Sources,
    folders_only: bool,
) -> Vec<Candidate> {
    let split = query.rfind('/').map_or(0, |at| at + 1);
    let (folder_part, prefix) = query.split_at(split);
    let folder = resolve(folder_part, request);
    let hidden = prefix.starts_with('.');
    sources
        .files(&folder)
        .into_iter()
        .filter(|entry| (hidden || !entry.name.starts_with('.')) && (entry.folder || !folders_only))
        .map(|entry| {
            let kind = if entry.folder {
                Kind::Folder
            } else {
                Kind::File
            };
            let suffix = if entry.folder { "/" } else { " " };
            let label = if entry.folder {
                format!("{}/", entry.name)
            } else {
                entry.name.clone()
            };
            let mut candidate = Candidate::new(
                kind,
                vec![format!("{folder_part}{}", entry.name)],
                None,
                suffix,
            );
            candidate.label = Some(label);
            candidate
        })
        .collect()
}

/// Resolves the folder part of a typed path.
///
/// # Arguments
/// * `folder_part` - The typed text up to and including the last `/`.
/// * `request` - The pane's folders.
///
/// # Returns
/// The absolute folder to list.
fn resolve(folder_part: &str, request: &Request<'_>) -> PathBuf {
    if folder_part.is_empty() {
        return request.cwd.to_path_buf();
    }
    if folder_part.starts_with('/') && folder_part.trim_matches('/').is_empty() {
        return PathBuf::from("/");
    }
    let trimmed = folder_part.trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return request.home.join(rest);
    }
    if trimmed == "~" {
        return request.home.to_path_buf();
    }
    request
        .cwd
        .join(trimmed)
        .components()
        .filter(|part| *part != Component::CurDir)
        .collect()
}

/// Writes a value so the shell reads it back unchanged, in the word's quoting style.
///
/// # Arguments
/// * `value` - The value.
/// * `style` - The quote the word opened with, if any.
/// * `close` - Whether to close the quote.
///
/// # Returns
/// The shell text.
pub fn escape(value: &str, style: Option<Quote>, close: bool) -> String {
    let (home, rest) = match value.strip_prefix("~/") {
        Some(rest) => ("~/", rest),
        None => ("", value),
    };
    match style {
        None => {
            let mut out = String::from(home);
            for (index, ch) in rest.char_indices() {
                let leading_only = ch == '~' || ch == '#' || ch == '=';
                if SPECIAL.contains(&ch) && (!leading_only || (index == 0 && home.is_empty())) {
                    out.push('\\');
                }
                out.push(ch);
            }
            out
        }
        Some(Quote::Single) if !rest.contains('\'') => {
            format!("{home}'{rest}{}", if close { "'" } else { "" })
        }
        Some(Quote::Single | Quote::Double) => {
            let mut out = format!("{home}\"");
            for ch in rest.chars() {
                if matches!(ch, '"' | '\\' | '$' | '`') {
                    out.push('\\');
                }
                out.push(ch);
            }
            if close {
                out.push('"');
            }
            out
        }
    }
}

/// Tells whether a name matches the typed word.
///
/// # Arguments
/// * `name` - The candidate name.
/// * `query` - The typed word.
/// * `exact_case` - Whether case must match.
///
/// # Returns
/// `Some(true)` for a match with the same case, `Some(false)` for a case-insensitive one, `None` otherwise.
fn matches(name: &str, query: &str, exact_case: bool) -> Option<bool> {
    if name.starts_with(query) {
        return Some(true);
    }
    (!exact_case && name.to_lowercase().starts_with(&query.to_lowercase())).then_some(false)
}

/// Filters, orders and trims the candidates, then builds their inserts.
///
/// # Arguments
/// * `candidates` - Everything the context allows.
/// * `query` - The typed word.
/// * `style` - The word's quoting.
///
/// # Returns
/// At most [`MAX_ITEMS`] items, best first, without duplicate inserts.
fn rank(candidates: Vec<Candidate>, query: &str, style: Option<Quote>) -> Vec<Item> {
    let mut scored: Vec<(bool, bool, Candidate, String)> = candidates
        .into_iter()
        .filter_map(|candidate| {
            let (name, same_case) = candidate.names.iter().find_map(|name| {
                matches(name, query, candidate.exact_case).map(|case| (name.clone(), case))
            })?;
            Some((name == query, same_case, candidate, name))
        })
        .collect();
    scored.sort_by(|left, right| {
        let typed = !query.is_empty();
        let key = |entry: &(bool, bool, Candidate, String)| {
            (
                Reverse(entry.0),
                Reverse(entry.1),
                Reverse(entry.2.priority),
                entry.2.kind,
                entry.2.order,
                if typed { entry.3.len() } else { 0 },
            )
        };
        key(left)
            .cmp(&key(right))
            .then_with(|| left.3.to_lowercase().cmp(&right.3.to_lowercase()))
            .then_with(|| left.3.cmp(&right.3))
    });
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for (_, _, candidate, name) in scored {
        let (insert, caret) = match &candidate.insert {
            Some(value) => match value.find(CURSOR_MARK) {
                Some(at) => (value.replacen(CURSOR_MARK, "", 1), Some(at)),
                None => (value.clone(), None),
            },
            None => {
                let close = candidate.suffix != "/";
                (
                    format!("{}{}", escape(&name, style, close), candidate.suffix),
                    None,
                )
            }
        };
        if !seen.insert(insert.clone()) {
            continue;
        }
        let label = candidate.label.unwrap_or(name);
        items.push(Item {
            kind: candidate.kind,
            label,
            detail: candidate.detail,
            insert,
            caret,
        });
        if items.len() == MAX_ITEMS {
            break;
        }
    }
    items
}
