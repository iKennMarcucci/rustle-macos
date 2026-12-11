use std::collections::HashSet;
use std::sync::Arc;

use super::Sources;
use super::words::Word;
use crate::specs::{Arg, Opt, Spec};

const MAX_LOADS: usize = 8;
const PREFIXES: &[&str] = &[
    "!",
    "{",
    "if",
    "then",
    "else",
    "elif",
    "do",
    "while",
    "until",
    "time",
    "nohup",
    "exec",
    "command",
    "builtin",
    "noglob",
    "nocorrect",
];

#[derive(Clone)]
pub struct Node {
    root: Arc<Spec>,
    path: Vec<usize>,
}

impl Node {
    /// Returns the command's spec the walk started from.
    ///
    /// # Returns
    /// The root spec.
    pub fn root(&self) -> &Spec {
        &self.root
    }

    /// Starts at a spec's root.
    ///
    /// # Arguments
    /// * `root` - The spec.
    ///
    /// # Returns
    /// The node.
    fn new(root: Arc<Spec>) -> Self {
        Self {
            root,
            path: Vec::new(),
        }
    }

    /// Returns the command this node stands for.
    ///
    /// # Returns
    /// The subcommand at the path, or the root.
    pub fn spec(&self) -> &Spec {
        self.path.iter().fold(&*self.root, |node, index| {
            node.subcommands.get(*index).unwrap_or(node)
        })
    }

    /// Tells whether this node is the spec's root.
    ///
    /// # Returns
    /// True before any subcommand.
    pub fn is_root(&self) -> bool {
        self.path.is_empty()
    }
}

pub struct SpecContext {
    pub node: Node,
    pub subcommands: bool,
    pub arg: Option<Arg>,
    pub pending: Option<Arg>,
    pub options: Vec<Opt>,
    pub options_allowed: bool,
}

pub enum Context {
    Command,
    Files,
    Spec(Box<SpecContext>),
}

struct Walker<'a> {
    sources: &'a dyn Sources,
    node: Node,
    arg_index: usize,
    positional: bool,
    pending: Vec<Arg>,
    persistent: Vec<Opt>,
    used: HashSet<String>,
    double_dash: bool,
    loads: usize,
}

/// Tells whether a word assigns a variable, as in `NAME=value`.
///
/// # Arguments
/// * `word` - The word's text.
///
/// # Returns
/// True for an assignment.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

/// Finds the spec for a command word.
///
/// # Arguments
/// * `sources` - Where specs come from.
/// * `word` - The command word, possibly a path.
///
/// # Returns
/// The spec, or `None`.
pub fn spec_for(sources: &dyn Sources, word: &str) -> Option<Arc<Spec>> {
    let name = word.rsplit('/').next().unwrap_or(word);
    (!name.is_empty()).then(|| sources.spec(name)).flatten()
}

/// Works out what the word under the cursor completes.
///
/// # Arguments
/// * `words` - The finished words of the current command.
/// * `current` - The word under the cursor.
/// * `sources` - Where specs come from.
///
/// # Returns
/// The context.
pub fn context(words: &[Word], current: &Word, sources: &dyn Sources) -> Context {
    if current.redirect {
        return Context::Files;
    }
    let mut words = words.iter().filter(|word| !word.redirect).peekable();
    while words
        .peek()
        .is_some_and(|word| PREFIXES.contains(&word.text.as_str()) || is_assignment(&word.text))
    {
        words.next();
    }
    let Some(command) = words.next() else {
        return Context::Command;
    };
    let Some(root) = spec_for(sources, &command.text) else {
        return Context::Files;
    };
    let mut walker = Walker {
        sources,
        node: Node::new(root),
        arg_index: 0,
        positional: false,
        pending: Vec::new(),
        persistent: Vec::new(),
        used: HashSet::new(),
        double_dash: false,
        loads: 0,
    };
    for word in words {
        if let Some(next) = walker.step(&word.text) {
            return next;
        }
    }
    walker.finish(&current.text)
}

impl Walker<'_> {
    /// Tells whether options are still parsed at this point.
    ///
    /// # Returns
    /// False after `--` or, for commands that want options first, after a positional argument.
    fn options_allowed(&self) -> bool {
        !self.double_dash && !(self.node.spec().options_first && self.positional)
    }

    /// Finds an option by name among the node's options and the inherited persistent ones.
    ///
    /// # Arguments
    /// * `name` - The option name.
    ///
    /// # Returns
    /// A copy of the option, or `None`.
    fn option(&self, name: &str) -> Option<Opt> {
        self.node
            .spec()
            .options
            .iter()
            .chain(&self.persistent)
            .find(|option| option.names.iter().any(|known| known == name))
            .cloned()
    }

    /// Records a parsed option.
    ///
    /// # Arguments
    /// * `option` - The option.
    /// * `inline` - Whether its value came in the same word.
    fn take_option(&mut self, option: Opt, inline: bool) {
        self.used.extend(option.names.iter().cloned());
        self.pending = if inline {
            option.args.iter().skip(1).cloned().collect()
        } else {
            option.args.clone()
        };
        if option.persistent && !self.persistent.contains(&option) {
            self.persistent.push(option);
        }
    }

    /// Replaces the node with a loaded spec.
    ///
    /// # Arguments
    /// * `key` - The `loadSpec` key.
    ///
    /// # Returns
    /// False when the spec is unknown or too many loads happened.
    fn load(&mut self, key: &str) -> bool {
        if self.loads >= MAX_LOADS {
            return false;
        }
        self.loads += 1;
        match self.sources.spec(key) {
            Some(spec) => {
                self.enter(Node::new(spec));
                true
            }
            None => false,
        }
    }

    /// Moves into a command node and resets the positional state.
    ///
    /// # Arguments
    /// * `node` - The node.
    fn enter(&mut self, node: Node) {
        self.node = node;
        self.arg_index = 0;
        self.positional = false;
        self.pending.clear();
    }

    /// Consumes one finished word.
    ///
    /// # Arguments
    /// * `word` - The word's text.
    ///
    /// # Returns
    /// A final context when the rest of the command is out of the spec's reach.
    fn step(&mut self, word: &str) -> Option<Context> {
        let dashed = word.len() > 1 && word.starts_with('-') && self.options_allowed();
        if let Some(arg) = self.pending.first() {
            let interrupted = dashed && (arg.optional || (arg.variadic && arg.options_break));
            if !interrupted {
                if !arg.variadic {
                    self.pending.remove(0);
                }
                return None;
            }
            self.pending.clear();
        }
        if word == "--" && self.options_allowed() {
            self.double_dash = true;
            return None;
        }
        if dashed {
            self.parse_option(word);
            return None;
        }
        self.positional_word(word)
    }

    /// Parses an option word: `--name`, `--name=value`, or chained short flags.
    ///
    /// # Arguments
    /// * `word` - The word.
    fn parse_option(&mut self, word: &str) {
        if let Some(option) = self.option(word) {
            self.take_option(option, false);
            return;
        }
        if let Some((name, _)) = word.split_once('=')
            && let Some(option) = self.option(name)
        {
            self.take_option(option, true);
            return;
        }
        if self.node.spec().posix_noncompliant || word.starts_with("--") {
            return;
        }
        let flags: Vec<char> = word.chars().skip(1).collect();
        for (index, flag) in flags.iter().enumerate() {
            let Some(option) = self.option(&format!("-{flag}")) else {
                return;
            };
            let last = index + 1 == flags.len();
            let takes_value = !option.args.is_empty();
            self.take_option(option, !last && takes_value);
            if takes_value {
                return;
            }
        }
    }

    /// Consumes a positional word: a subcommand, an argument, or a nested command.
    ///
    /// # Arguments
    /// * `word` - The word.
    ///
    /// # Returns
    /// A final context when the word starts a command without a spec.
    fn positional_word(&mut self, word: &str) -> Option<Context> {
        if !self.positional {
            let found = self
                .node
                .spec()
                .subcommands
                .iter()
                .position(|sub| sub.names.iter().any(|name| name == word));
            if let Some(index) = found {
                let inherited: Vec<Opt> = self
                    .node
                    .spec()
                    .options
                    .iter()
                    .filter(|option| option.persistent && !self.persistent.contains(option))
                    .cloned()
                    .collect();
                self.persistent.extend(inherited);
                let mut node = self.node.clone();
                node.path.push(index);
                let load = node.spec().load.clone();
                self.enter(node);
                if let Some(key) = load {
                    self.load(&key);
                }
                return None;
            }
        }
        let spec = self.node.spec();
        let arg = spec
            .args
            .get(self.arg_index)
            .or_else(|| spec.args.last().filter(|arg| arg.variadic))
            .cloned();
        self.positional = true;
        let arg = arg?;
        if !arg.variadic {
            self.arg_index += 1;
        }
        if arg.command {
            return match spec_for(self.sources, word) {
                Some(root) => {
                    self.persistent.clear();
                    self.used.clear();
                    self.enter(Node::new(root));
                    None
                }
                None => Some(Context::Files),
            };
        }
        if let Some(key) = &arg.load {
            let key = key.clone();
            self.load(&key);
        }
        None
    }

    /// Describes what the word under the cursor can be.
    ///
    /// # Arguments
    /// * `query` - The word under the cursor.
    ///
    /// # Returns
    /// The context.
    fn finish(self, query: &str) -> Context {
        let options_allowed = self.options_allowed();
        let spec = self.node.spec();
        let pending = self
            .pending
            .first()
            .filter(|arg| !(query.starts_with('-') && (arg.optional || arg.variadic)))
            .cloned();
        let arg = spec
            .args
            .get(self.arg_index)
            .or_else(|| spec.args.last().filter(|arg| arg.variadic))
            .cloned();
        let options = spec
            .options
            .iter()
            .chain(&self.persistent)
            .filter(|option| {
                option.repeatable || !option.names.iter().any(|name| self.used.contains(name))
            })
            .cloned()
            .collect();
        Context::Spec(Box::new(SpecContext {
            subcommands: !self.positional,
            node: self.node.clone(),
            arg,
            pending,
            options,
            options_allowed,
        }))
    }
}
