use std::collections::HashMap;

use super::{Arg, Generator, Opt, Spec, Suggestion, Templates};

const MAX_DEPTH: usize = 64;
const MAX_VARINT_BYTES: usize = 10;

const SPEC_HIDDEN: u8 = 1;
const SPEC_POSIX: u8 = 2;
const SPEC_OPTIONS_FIRST: u8 = 4;
const OPT_PERSISTENT: u8 = 1;
const OPT_REPEATABLE: u8 = 2;
const OPT_REQUIRED: u8 = 4;
const OPT_HIDDEN: u8 = 8;
const ARG_OPTIONAL: u8 = 1;
const ARG_VARIADIC: u8 = 2;
const ARG_COMMAND: u8 = 4;
const ARG_OPTIONS_BREAK: u8 = 8;
const TEMPLATE_FILES: u8 = 1;
const TEMPLATE_FOLDERS: u8 = 2;
const TEMPLATE_HISTORY: u8 = 4;
const GENERATOR_POST: u8 = 8;

/// Appends an unsigned LEB128 number.
///
/// # Arguments
/// * `out` - The destination.
/// * `value` - The number.
pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Packs boolean fields into one byte.
///
/// # Arguments
/// * `bits` - Pairs of flag value and whether it is set.
///
/// # Returns
/// The byte.
fn flags(bits: &[(u8, bool)]) -> u8 {
    bits.iter()
        .filter(|(_, set)| *set)
        .fold(0, |byte, (bit, _)| byte | bit)
}

/// Packs templates into flag bits.
///
/// # Arguments
/// * `templates` - The templates.
///
/// # Returns
/// The bits.
fn template_bits(templates: Templates) -> u8 {
    flags(&[
        (TEMPLATE_FILES, templates.files),
        (TEMPLATE_FOLDERS, templates.folders),
        (TEMPLATE_HISTORY, templates.history),
    ])
}

/// Unpacks templates from flag bits.
///
/// # Arguments
/// * `byte` - The bits.
///
/// # Returns
/// The templates.
fn templates_from(byte: u8) -> Templates {
    Templates {
        files: byte & TEMPLATE_FILES != 0,
        folders: byte & TEMPLATE_FOLDERS != 0,
        history: byte & TEMPLATE_HISTORY != 0,
    }
}

#[derive(Default)]
pub struct Writer {
    strings: Vec<String>,
    lookup: HashMap<String, u64>,
    body: Vec<u8>,
}

impl Writer {
    /// Encodes one spec tree with its own string table.
    ///
    /// # Arguments
    /// * `spec` - The root spec.
    ///
    /// # Returns
    /// The string table followed by the tree.
    pub fn chunk(spec: &Spec) -> Vec<u8> {
        let mut writer = Self::default();
        writer.spec(spec);
        let mut out = Vec::new();
        put_varint(&mut out, writer.strings.len() as u64);
        for text in &writer.strings {
            put_varint(&mut out, text.len() as u64);
            out.extend_from_slice(text.as_bytes());
        }
        out.extend_from_slice(&writer.body);
        out
    }

    /// Writes a number into the tree.
    ///
    /// # Arguments
    /// * `value` - The number.
    fn number(&mut self, value: u64) {
        put_varint(&mut self.body, value);
    }

    /// Finds or adds a string in the table.
    ///
    /// # Arguments
    /// * `text` - The string.
    ///
    /// # Returns
    /// Its index.
    fn intern(&mut self, text: &str) -> u64 {
        let next = self.strings.len() as u64;
        *self.lookup.entry(text.to_string()).or_insert_with(|| {
            self.strings.push(text.to_string());
            next
        })
    }

    /// Writes a reference to an interned string.
    ///
    /// # Arguments
    /// * `text` - The string.
    fn text(&mut self, text: &str) {
        let index = self.intern(text);
        self.number(index);
    }

    /// Writes an optional string as 0 or its index plus one.
    ///
    /// # Arguments
    /// * `text` - The string, if any.
    fn maybe(&mut self, text: Option<&str>) {
        let value = text.map_or(0, |text| self.intern(text) + 1);
        self.number(value);
    }

    /// Writes a list of strings.
    ///
    /// # Arguments
    /// * `texts` - The strings.
    fn texts(&mut self, texts: &[String]) {
        self.number(texts.len() as u64);
        for text in texts {
            self.text(text);
        }
    }

    /// Writes an optional priority as 0 or the value plus one.
    ///
    /// # Arguments
    /// * `priority` - The priority, if any.
    fn priority(&mut self, priority: Option<u8>) {
        self.number(priority.map_or(0, |value| u64::from(value) + 1));
    }

    /// Writes a command or subcommand.
    ///
    /// # Arguments
    /// * `spec` - The command.
    fn spec(&mut self, spec: &Spec) {
        self.texts(&spec.names);
        self.maybe(spec.description.as_deref());
        self.body.push(flags(&[
            (SPEC_HIDDEN, spec.hidden),
            (SPEC_POSIX, spec.posix_noncompliant),
            (SPEC_OPTIONS_FIRST, spec.options_first),
        ]));
        self.priority(spec.priority);
        self.maybe(spec.insert.as_deref());
        self.maybe(spec.load.as_deref());
        self.number(spec.options.len() as u64);
        for option in &spec.options {
            self.option(option);
        }
        self.args(&spec.args);
        self.suggestions(&spec.additional);
        self.number(spec.subcommands.len() as u64);
        for sub in &spec.subcommands {
            self.spec(sub);
        }
    }

    /// Writes an option.
    ///
    /// # Arguments
    /// * `option` - The option.
    fn option(&mut self, option: &Opt) {
        self.texts(&option.names);
        self.maybe(option.description.as_deref());
        self.body.push(flags(&[
            (OPT_PERSISTENT, option.persistent),
            (OPT_REPEATABLE, option.repeatable),
            (OPT_REQUIRED, option.required),
            (OPT_HIDDEN, option.hidden),
        ]));
        self.maybe(option.separator.as_deref());
        self.priority(option.priority);
        self.maybe(option.insert.as_deref());
        self.args(&option.args);
    }

    /// Writes a list of arguments.
    ///
    /// # Arguments
    /// * `args` - The arguments.
    fn args(&mut self, args: &[Arg]) {
        self.number(args.len() as u64);
        for arg in args {
            self.maybe(arg.name.as_deref());
            self.maybe(arg.description.as_deref());
            self.body.push(
                flags(&[
                    (ARG_OPTIONAL, arg.optional),
                    (ARG_VARIADIC, arg.variadic),
                    (ARG_COMMAND, arg.command),
                    (ARG_OPTIONS_BREAK, arg.options_break),
                ]) | (template_bits(arg.templates) << 4),
            );
            self.maybe(arg.load.as_deref());
            self.suggestions(&arg.suggestions);
            self.number(arg.generators.len() as u64);
            for generator in &arg.generators {
                self.generator(generator);
            }
        }
    }

    /// Writes a generator's static parts.
    ///
    /// # Arguments
    /// * `generator` - The generator.
    fn generator(&mut self, generator: &Generator) {
        self.texts(&generator.script);
        self.maybe(generator.split.as_deref());
        self.body.push(
            template_bits(generator.templates) | if generator.post { GENERATOR_POST } else { 0 },
        );
    }

    /// Writes a list of static suggestions.
    ///
    /// # Arguments
    /// * `suggestions` - The suggestions.
    fn suggestions(&mut self, suggestions: &[Suggestion]) {
        self.number(suggestions.len() as u64);
        for suggestion in suggestions {
            self.texts(&suggestion.names);
            self.maybe(suggestion.description.as_deref());
            self.maybe(suggestion.insert.as_deref());
            self.priority(suggestion.priority);
            self.body.push(u8::from(suggestion.hidden));
        }
    }
}

pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    strings: Vec<&'a str>,
}

impl<'a> Reader<'a> {
    /// Starts reading raw bytes without a string table.
    ///
    /// # Arguments
    /// * `bytes` - The data.
    ///
    /// # Returns
    /// The reader at the first byte.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            strings: Vec::new(),
        }
    }

    /// Decodes a chunk written by [`Writer::chunk`].
    ///
    /// # Arguments
    /// * `bytes` - The decompressed chunk.
    ///
    /// # Returns
    /// The spec tree, or `None` when the data is damaged.
    pub fn chunk(bytes: &'a [u8]) -> Option<Spec> {
        let mut reader = Self::new(bytes);
        let count = reader.count()?;
        let mut strings = Vec::with_capacity(count);
        for _ in 0..count {
            let len = reader.count()?;
            strings.push(std::str::from_utf8(reader.take(len)?).ok()?);
        }
        reader.strings = strings;
        let spec = reader.spec(0)?;
        (reader.pos == bytes.len()).then_some(spec)
    }

    /// Tells how far the reader got.
    ///
    /// # Returns
    /// The next byte's offset.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Takes some bytes.
    ///
    /// # Arguments
    /// * `len` - How many.
    ///
    /// # Returns
    /// The bytes, or `None` past the end.
    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let slice = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    /// Reads one byte.
    ///
    /// # Returns
    /// The byte, or `None` past the end.
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(byte)
    }

    /// Reads an unsigned LEB128 number.
    ///
    /// # Returns
    /// The number, or `None` when it is cut short or too long.
    pub fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for index in 0..MAX_VARINT_BYTES {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << (7 * index);
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    /// Reads a count that cannot exceed the bytes left, so damaged data never allocates much.
    ///
    /// # Returns
    /// The count, or `None` when it is impossible.
    pub fn count(&mut self) -> Option<usize> {
        let value = usize::try_from(self.varint()?).ok()?;
        (value <= self.bytes.len() - self.pos).then_some(value)
    }

    /// Reads a string reference.
    ///
    /// # Returns
    /// The string, or `None` for a bad index.
    fn text(&mut self) -> Option<String> {
        let index = usize::try_from(self.varint()?).ok()?;
        self.strings.get(index).map(|text| (*text).to_string())
    }

    /// Reads an optional string reference.
    ///
    /// # Returns
    /// `Some(None)` for no string, `None` for a bad index.
    fn maybe(&mut self) -> Option<Option<String>> {
        let index = usize::try_from(self.varint()?).ok()?;
        match index.checked_sub(1) {
            None => Some(None),
            Some(index) => self
                .strings
                .get(index)
                .map(|text| Some((*text).to_string())),
        }
    }

    /// Reads a list of string references.
    ///
    /// # Returns
    /// The strings, or `None` when damaged.
    fn texts(&mut self) -> Option<Vec<String>> {
        let count = self.count()?;
        (0..count).map(|_| self.text()).collect()
    }

    /// Reads an optional priority.
    ///
    /// # Returns
    /// `Some(None)` for none, `None` when out of range.
    fn priority(&mut self) -> Option<Option<u8>> {
        match self.varint()? {
            0 => Some(None),
            value => u8::try_from(value - 1).ok().map(Some),
        }
    }

    /// Reads a command or subcommand.
    ///
    /// # Arguments
    /// * `depth` - How deep in the tree it is, bounded so damaged data cannot recurse forever.
    ///
    /// # Returns
    /// The command, or `None` when damaged.
    fn spec(&mut self, depth: usize) -> Option<Spec> {
        if depth > MAX_DEPTH {
            return None;
        }
        let names = self.texts()?;
        let description = self.maybe()?;
        let bits = self.byte()?;
        let priority = self.priority()?;
        let insert = self.maybe()?;
        let load = self.maybe()?;
        let count = self.count()?;
        let options = (0..count)
            .map(|_| self.option())
            .collect::<Option<Vec<_>>>()?;
        let args = self.args()?;
        let additional = self.suggestions()?;
        let count = self.count()?;
        let subcommands = (0..count)
            .map(|_| self.spec(depth + 1))
            .collect::<Option<Vec<_>>>()?;
        Some(Spec {
            names,
            description,
            subcommands,
            options,
            args,
            load,
            hidden: bits & SPEC_HIDDEN != 0,
            posix_noncompliant: bits & SPEC_POSIX != 0,
            options_first: bits & SPEC_OPTIONS_FIRST != 0,
            priority,
            insert,
            additional,
        })
    }

    /// Reads an option.
    ///
    /// # Returns
    /// The option, or `None` when damaged.
    fn option(&mut self) -> Option<Opt> {
        let names = self.texts()?;
        let description = self.maybe()?;
        let bits = self.byte()?;
        let separator = self.maybe()?;
        let priority = self.priority()?;
        let insert = self.maybe()?;
        let args = self.args()?;
        Some(Opt {
            names,
            description,
            args,
            persistent: bits & OPT_PERSISTENT != 0,
            repeatable: bits & OPT_REPEATABLE != 0,
            required: bits & OPT_REQUIRED != 0,
            hidden: bits & OPT_HIDDEN != 0,
            separator,
            priority,
            insert,
        })
    }

    /// Reads a list of arguments.
    ///
    /// # Returns
    /// The arguments, or `None` when damaged.
    fn args(&mut self) -> Option<Vec<Arg>> {
        let count = self.count()?;
        (0..count)
            .map(|_| {
                let name = self.maybe()?;
                let description = self.maybe()?;
                let bits = self.byte()?;
                let load = self.maybe()?;
                let suggestions = self.suggestions()?;
                let count = self.count()?;
                let generators = (0..count)
                    .map(|_| self.generator())
                    .collect::<Option<Vec<_>>>()?;
                Some(Arg {
                    name,
                    description,
                    optional: bits & ARG_OPTIONAL != 0,
                    variadic: bits & ARG_VARIADIC != 0,
                    command: bits & ARG_COMMAND != 0,
                    options_break: bits & ARG_OPTIONS_BREAK != 0,
                    load,
                    templates: templates_from(bits >> 4),
                    suggestions,
                    generators,
                })
            })
            .collect()
    }

    /// Reads a generator.
    ///
    /// # Returns
    /// The generator, or `None` when damaged.
    fn generator(&mut self) -> Option<Generator> {
        let script = self.texts()?;
        let split = self.maybe()?;
        let bits = self.byte()?;
        Some(Generator {
            script,
            split,
            templates: templates_from(bits),
            post: bits & GENERATOR_POST != 0,
        })
    }

    /// Reads a list of static suggestions.
    ///
    /// # Returns
    /// The suggestions, or `None` when damaged.
    fn suggestions(&mut self) -> Option<Vec<Suggestion>> {
        let count = self.count()?;
        (0..count)
            .map(|_| {
                let names = self.texts()?;
                let description = self.maybe()?;
                let insert = self.maybe()?;
                let priority = self.priority()?;
                let hidden = self.byte()? != 0;
                Some(Suggestion {
                    names,
                    description,
                    insert,
                    priority,
                    hidden,
                })
            })
            .collect()
    }
}
