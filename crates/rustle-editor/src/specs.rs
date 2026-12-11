mod codec;
mod pack;

pub use pack::{Decompress, SpecPack, encode};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Templates {
    pub files: bool,
    pub folders: bool,
    pub history: bool,
}

impl Templates {
    /// Tells whether no template is set.
    ///
    /// # Returns
    /// True when the item suggests neither paths nor history.
    pub fn is_empty(self) -> bool {
        !self.files && !self.folders && !self.history
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Suggestion {
    pub names: Vec<String>,
    pub description: Option<String>,
    pub insert: Option<String>,
    pub priority: Option<u8>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Generator {
    pub script: Vec<String>,
    pub split: Option<String>,
    pub templates: Templates,
    pub post: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arg {
    pub name: Option<String>,
    pub description: Option<String>,
    pub optional: bool,
    pub variadic: bool,
    pub command: bool,
    pub options_break: bool,
    pub load: Option<String>,
    pub templates: Templates,
    pub suggestions: Vec<Suggestion>,
    pub generators: Vec<Generator>,
}

impl Default for Arg {
    /// Builds a required, single, plain argument.
    ///
    /// # Returns
    /// The argument; options may interrupt it when it becomes variadic.
    fn default() -> Self {
        Self {
            name: None,
            description: None,
            optional: false,
            variadic: false,
            command: false,
            options_break: true,
            load: None,
            templates: Templates::default(),
            suggestions: Vec::new(),
            generators: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opt {
    pub names: Vec<String>,
    pub description: Option<String>,
    pub args: Vec<Arg>,
    pub persistent: bool,
    pub repeatable: bool,
    pub required: bool,
    pub hidden: bool,
    pub separator: Option<String>,
    pub priority: Option<u8>,
    pub insert: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spec {
    pub names: Vec<String>,
    pub description: Option<String>,
    pub subcommands: Vec<Spec>,
    pub options: Vec<Opt>,
    pub args: Vec<Arg>,
    pub load: Option<String>,
    pub hidden: bool,
    pub posix_noncompliant: bool,
    pub options_first: bool,
    pub priority: Option<u8>,
    pub insert: Option<String>,
    pub additional: Vec<Suggestion>,
}

impl Spec {
    /// Finds a subcommand by one of its names.
    ///
    /// # Arguments
    /// * `word` - The typed word.
    ///
    /// # Returns
    /// The subcommand, or `None`.
    pub fn subcommand(&self, word: &str) -> Option<&Spec> {
        self.subcommands
            .iter()
            .find(|sub| sub.names.iter().any(|name| name == word))
    }
}
