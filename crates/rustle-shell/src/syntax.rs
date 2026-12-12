use std::ops::Range;

use crate::ShellKind;
use crate::metadata::ShellMetadata;

pub const RESERVED_WORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "case", "esac", "for", "select", "while", "until", "do",
    "done", "in", "function", "time", "{", "}", "!", "[[", "coproc",
];
const PRECOMMANDS: &[&str] = &[
    "command",
    "builtin",
    "exec",
    "nohup",
    "nice",
    "env",
    "sudo",
    "doas",
    "xargs",
    "noglob",
    "nocorrect",
];
const OPERATORS: &[&str] = &[";;&", "&&", "||", ";;", ";&", "|&", "|", "&", ";"];
const REDIRECTIONS: &[&str] = &[
    "&>>", "<<<", "<<-", "&>", "<<", "<>", "<&", ">>", ">&", ">|", "<", ">",
];
const CONDITION_OPERATORS: &[&str] = &["&&", "||", "(", ")", "<", ">", "&", "|", ";"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Command,
    Function,
    Argument,
    Option,
    Keyword,
    Assignment,
    String,
    Expansion,
    Operator,
    Redirection,
    Heredoc,
    Comment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub kind: SpanKind,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandWord {
    pub range: Range<usize>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analysis {
    pub spans: Vec<Span>,
    pub commands: Vec<CommandWord>,
    pub complete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dialect {
    pub zsh: bool,
    pub comments: bool,
}

impl Dialect {
    /// Picks the grammar details of a shell under its current options.
    ///
    /// # Arguments
    /// * `kind` - The shell family.
    /// * `metadata` - The latest metadata, which carries zsh's `interactivecomments`.
    ///
    /// # Returns
    /// The dialect; bash always reads `#` comments, zsh only with the option set.
    pub fn new(kind: ShellKind, metadata: &ShellMetadata) -> Self {
        let zsh = kind == ShellKind::Zsh;
        Self {
            zsh,
            comments: !zsh || metadata.option("comments"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closer {
    End,
    Paren,
    Backtick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CasePart {
    Subject,
    In,
    Pattern,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Group(char),
    Block(&'static str),
    Case(CasePart),
    Condition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Command,
    Argument,
    Precommand,
    LoopName,
    LoopIn,
    FunctionName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    File,
    Delimiter(bool),
}

struct Word {
    range: Range<usize>,
    covered: Vec<Range<usize>>,
    literal: Option<String>,
}

struct Lexer<'a> {
    text: &'a str,
    dialect: Dialect,
    pos: usize,
    spans: Vec<Span>,
    commands: Vec<CommandWord>,
    frames: Vec<Frame>,
    heredocs: Vec<(String, bool)>,
    next: Next,
    target: Option<Target>,
    trailing: bool,
    open: bool,
    backticks: usize,
}

/// Splits shell input into highlight spans and command words, and tells whether it is complete.
///
/// # Arguments
/// * `text` - The editor text.
/// * `dialect` - The shell's grammar details.
///
/// # Returns
/// Spans in text order, command words, and whether the shell would run it without asking for more.
pub fn analyze(text: &str, dialect: Dialect) -> Analysis {
    let mut lexer = Lexer {
        text,
        dialect,
        pos: 0,
        spans: Vec::new(),
        commands: Vec::new(),
        frames: Vec::new(),
        heredocs: Vec::new(),
        next: Next::Command,
        target: None,
        trailing: false,
        open: false,
        backticks: 0,
    };
    lexer.list(Closer::End);
    if lexer.frames.last() == Some(&Frame::Case(CasePart::Subject)) {
        lexer.frames.pop();
    }
    let complete =
        !lexer.open && !lexer.trailing && lexer.frames.is_empty() && lexer.heredocs.is_empty();
    let mut spans = lexer.spans;
    spans.retain(|span| !span.range.is_empty());
    spans.sort_by_key(|span| span.range.start);
    Analysis {
        spans,
        commands: lexer.commands,
        complete,
    }
}

impl Lexer<'_> {
    /// Reads commands until the closer, returning whether it was found.
    ///
    /// # Arguments
    /// * `closer` - What ends this list: the end of text, `)` or a backtick.
    ///
    /// # Returns
    /// True when the closer was consumed (always for the end of text).
    fn list(&mut self, closer: Closer) -> bool {
        let base = self.frames.len();
        loop {
            self.skip_blanks();
            let Some(character) = self.peek() else {
                return closer == Closer::End;
            };
            if self.frames.last() == Some(&Frame::Condition) && character != '\n' {
                self.condition_token();
                continue;
            }
            match character {
                '\n' => self.newline(),
                '#' if self.dialect.comments => self.comment(),
                '`' if closer == Closer::Backtick => {
                    self.pos += 1;
                    return true;
                }
                ')' => {
                    if self.close_paren(base, closer) {
                        return true;
                    }
                }
                '(' => self.open_paren(),
                '<' | '>' if self.rest()[1..].starts_with('(') => self.process_substitution(),
                _ if self.rest().starts_with("((") && self.arithmetic_allowed() => {
                    self.arithmetic_command()
                }
                _ => {
                    if !self.operator() && !self.redirection() {
                        let word = self.word();
                        if word.range.is_empty() {
                            self.pos += character.len_utf8();
                        } else {
                            self.classify(word);
                        }
                    }
                }
            }
        }
    }

    /// Handles `)`: ends a case pattern, a subshell, a zsh loop list, or the enclosing substitution.
    ///
    /// # Arguments
    /// * `base` - Frames that belong to outer lists.
    /// * `closer` - What ends the current list.
    ///
    /// # Returns
    /// True when it closed the current list.
    fn close_paren(&mut self, base: usize, closer: Closer) -> bool {
        let inner = self.frames.len() > base;
        let start = self.pos;
        self.pos += 1;
        match self.frames.last().copied() {
            Some(Frame::Case(CasePart::Pattern)) if inner => {
                self.set_top(Frame::Case(CasePart::Body));
                self.next = Next::Command;
            }
            Some(Frame::Group('(')) if inner => {
                self.frames.pop();
                self.next = Next::Argument;
            }
            _ if self.next == Next::LoopIn => self.next = Next::Command,
            _ if closer == Closer::Paren => return true,
            _ => {}
        }
        self.push(SpanKind::Operator, start..self.pos);
        false
    }

    /// Handles `(`: a subshell in command position, otherwise a plain operator.
    fn open_paren(&mut self) {
        let start = self.pos;
        self.pos += 1;
        if self.next == Next::Command && !self.in_pattern() {
            self.frames.push(Frame::Group('('));
            self.trailing = false;
        }
        self.push(SpanKind::Operator, start..self.pos);
    }

    /// Reads `<(…)` or `>(…)` as a nested command list.
    fn process_substitution(&mut self) {
        let start = self.pos;
        self.pos += 2;
        self.push(SpanKind::Expansion, start..self.pos);
        if self.nested(Closer::Paren) {
            self.push(SpanKind::Expansion, self.pos - 1..self.pos);
        }
        self.target = None;
        self.trailing = false;
    }

    /// Reads one token inside `[[ … ]]`, where operators and words never start commands.
    fn condition_token(&mut self) {
        let start = self.pos;
        if let Some(operator) = CONDITION_OPERATORS
            .iter()
            .find(|op| self.rest().starts_with(**op))
        {
            self.pos += operator.len();
            self.push(SpanKind::Operator, start..self.pos);
            return;
        }
        let word = self.word();
        let raw = &self.text[word.range.clone()];
        if raw == "]]" {
            self.push(SpanKind::Keyword, word.range);
            self.frames.pop();
            self.next = Next::Argument;
            return;
        }
        let kind = if raw.starts_with('-') {
            SpanKind::Option
        } else {
            SpanKind::Argument
        };
        self.paint(&word, kind);
        if word.range.is_empty() {
            self.pos = (self.pos + 1..=self.text.len())
                .find(|index| self.text.is_char_boundary(*index))
                .unwrap_or(self.text.len());
        }
    }

    /// Tells whether `((` here starts an arithmetic command.
    ///
    /// # Returns
    /// True in command position and right after `for`.
    fn arithmetic_allowed(&self) -> bool {
        matches!(self.next, Next::Command | Next::LoopName) && self.target.is_none()
    }

    /// Reads `(( … ))` as one expansion.
    fn arithmetic_command(&mut self) {
        let start = self.pos;
        self.balanced('(', ')');
        self.push(SpanKind::Expansion, start..self.pos);
        self.trailing = false;
        self.next = Next::Argument;
    }

    /// Reads a control operator, updating command position and case state.
    ///
    /// # Returns
    /// False when no operator starts here.
    fn operator(&mut self) -> bool {
        let Some(operator) = OPERATORS.iter().find(|op| self.rest().starts_with(**op)) else {
            return false;
        };
        let start = self.pos;
        self.pos += operator.len();
        self.push(SpanKind::Operator, start..self.pos);
        self.target = None;
        match (*operator, self.frames.last().copied()) {
            ("|", Some(Frame::Case(CasePart::Pattern))) => {}
            (";;" | ";&" | ";;&", Some(Frame::Case(CasePart::Body))) => {
                self.set_top(Frame::Case(CasePart::Pattern));
            }
            ("|" | "|&" | "&&" | "||", _) => {
                self.trailing = true;
                self.next = Next::Command;
            }
            _ => self.next = Next::Command,
        }
        true
    }

    /// Reads a redirection operator with its optional file descriptor.
    ///
    /// # Returns
    /// False when no redirection starts here.
    fn redirection(&mut self) -> bool {
        let digits = self.rest().bytes().take_while(u8::is_ascii_digit).count();
        let after = &self.rest()[digits..];
        let Some(operator) = REDIRECTIONS.iter().find(|op| after.starts_with(**op)) else {
            return false;
        };
        if digits > 0 && operator.starts_with('&') {
            return false;
        }
        let start = self.pos;
        self.pos += digits + operator.len();
        self.push(SpanKind::Redirection, start..self.pos);
        self.target = Some(match *operator {
            "<<" => Target::Delimiter(false),
            "<<-" => Target::Delimiter(true),
            _ => Target::File,
        });
        true
    }

    /// Reads one word with its quotes and expansions.
    ///
    /// # Returns
    /// The word's range, the parts already painted, and its unquoted text when it has no expansions.
    fn word(&mut self) -> Word {
        let start = self.pos;
        let mut covered = Vec::new();
        let mut literal = Some(String::new());
        while let Some(character) = self.peek() {
            if character == '(' && self.glued_paren(start) {
                self.balanced('(', ')');
                literal = None;
                continue;
            }
            if matches!(character, ' ' | '\t' | '\n')
                || "|&;()<>".contains(character)
                || (character == '`' && self.backticks > 0)
            {
                break;
            }
            match character {
                '\\' => self.escape(&mut literal),
                '\'' => self.single_quoted(&mut covered, &mut literal),
                '"' => self.double_quoted(&mut covered, &mut literal),
                '$' => self.dollar(&mut covered, &mut literal, false),
                '`' => self.backtick(&mut covered, &mut literal),
                _ => {
                    append(&mut literal, character);
                    self.pos += character.len_utf8();
                }
            }
        }
        Word {
            range: start..self.pos,
            covered,
            literal,
        }
    }

    /// Tells whether a `(` belongs to the word before it: an array value, or a zsh glob group.
    ///
    /// # Arguments
    /// * `start` - Where the word started.
    ///
    /// # Returns
    /// True when the parenthesized part should be read as part of the word.
    fn glued_paren(&self, start: usize) -> bool {
        let prefix = &self.text[start..self.pos];
        if prefix.is_empty() {
            return false;
        }
        let array = assignment(prefix) == Some(prefix.len() - 1);
        let command = matches!(
            self.next,
            Next::Command | Next::Precommand | Next::FunctionName
        );
        array || (self.dialect.zsh && !command)
    }

    /// Reads a backslash escape inside a word; a backslash-newline joins lines.
    ///
    /// # Arguments
    /// * `literal` - The word's unquoted text.
    fn escape(&mut self, literal: &mut Option<String>) {
        self.pos += 1;
        match self.peek() {
            None => self.open = true,
            Some('\n') => self.pos += 1,
            Some(character) => {
                append(literal, character);
                self.pos += character.len_utf8();
            }
        }
    }

    /// Reads `'…'`.
    ///
    /// # Arguments
    /// * `covered` - Painted parts of the word.
    /// * `literal` - The word's unquoted text.
    fn single_quoted(&mut self, covered: &mut Vec<Range<usize>>, literal: &mut Option<String>) {
        let start = self.pos;
        let body = start + 1;
        match self.text[body..].find('\'') {
            Some(length) => {
                if let Some(text) = literal.as_mut() {
                    text.push_str(&self.text[body..body + length]);
                }
                self.pos = body + length + 1;
            }
            None => {
                self.open = true;
                self.pos = self.text.len();
            }
        }
        self.push(SpanKind::String, start..self.pos);
        covered.push(start..self.pos);
    }

    /// Reads `"…"`, painting expansions inside it.
    ///
    /// # Arguments
    /// * `covered` - Painted parts of the word.
    /// * `literal` - The word's unquoted text.
    fn double_quoted(&mut self, covered: &mut Vec<Range<usize>>, literal: &mut Option<String>) {
        let start = self.pos;
        self.pos += 1;
        let mut segment = start;
        loop {
            match self.peek() {
                None => {
                    self.open = true;
                    break;
                }
                Some('"') => {
                    self.pos += 1;
                    break;
                }
                Some('`') if self.backticks > 0 => break,
                Some('\\') => self.quoted_escape(literal),
                Some(character @ ('$' | '`')) => {
                    let before = self.pos;
                    let mut inner = Vec::new();
                    match character {
                        '$' => self.dollar(&mut inner, literal, true),
                        _ => self.backtick(&mut inner, literal),
                    }
                    if !inner.is_empty() {
                        self.push(SpanKind::String, segment..before);
                        segment = self.pos;
                    }
                }
                Some(character) => {
                    append(literal, character);
                    self.pos += character.len_utf8();
                }
            }
        }
        self.push(SpanKind::String, segment..self.pos);
        covered.push(start..self.pos);
    }

    /// Reads a backslash inside double quotes.
    ///
    /// # Arguments
    /// * `literal` - The word's unquoted text.
    fn quoted_escape(&mut self, literal: &mut Option<String>) {
        self.pos += 1;
        match self.peek() {
            None => self.open = true,
            Some('\n') => self.pos += 1,
            Some(character) => {
                if !"$`\"\\".contains(character) {
                    append(literal, '\\');
                }
                append(literal, character);
                self.pos += character.len_utf8();
            }
        }
    }

    /// Reads a `$` expansion: name, special parameter, `${…}`, `$(…)`, `$((…))` or `$'…'`.
    ///
    /// # Arguments
    /// * `covered` - Painted parts of the word.
    /// * `literal` - The word's unquoted text, cleared by an expansion.
    /// * `quoted` - True inside double quotes, where `$'` is literal.
    fn dollar(
        &mut self,
        covered: &mut Vec<Range<usize>>,
        literal: &mut Option<String>,
        quoted: bool,
    ) {
        let start = self.pos;
        let rest = &self.text[start + 1..];
        match rest.chars().next() {
            Some('(') if rest.starts_with("((") => {
                self.pos += 1;
                self.balanced('(', ')');
                self.push(SpanKind::Expansion, start..self.pos);
            }
            Some('(') => {
                self.pos += 2;
                self.push(SpanKind::Expansion, start..self.pos);
                if self.nested(Closer::Paren) {
                    self.push(SpanKind::Expansion, self.pos - 1..self.pos);
                }
            }
            Some('{') => {
                self.pos += 1;
                self.balanced('{', '}');
                self.push(SpanKind::Expansion, start..self.pos);
            }
            Some('\'') if !quoted => {
                self.pos += 1;
                self.ansi_quoted();
                self.push(SpanKind::String, start..self.pos);
            }
            Some(character) if character.is_ascii_alphabetic() || character == '_' => {
                let length = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len());
                self.pos += 1 + length;
                self.push(SpanKind::Expansion, start..self.pos);
            }
            Some(character) if character.is_ascii_digit() || "@*#?$!-".contains(character) => {
                self.pos += 2;
                self.push(SpanKind::Expansion, start..self.pos);
            }
            _ => {
                append(literal, '$');
                self.pos += 1;
                return;
            }
        }
        covered.push(start..self.pos);
        *literal = None;
    }

    /// Reads `` `…` `` as a nested command list.
    ///
    /// # Arguments
    /// * `covered` - Painted parts of the word.
    /// * `literal` - The word's unquoted text, cleared.
    fn backtick(&mut self, covered: &mut Vec<Range<usize>>, literal: &mut Option<String>) {
        let start = self.pos;
        self.pos += 1;
        self.push(SpanKind::Expansion, start..self.pos);
        self.backticks += 1;
        let closed = self.nested(Closer::Backtick);
        self.backticks -= 1;
        if closed {
            self.push(SpanKind::Expansion, self.pos - 1..self.pos);
        }
        covered.push(start..self.pos);
        *literal = None;
    }

    /// Reads a command list inside a substitution, keeping the outer word state.
    ///
    /// # Arguments
    /// * `closer` - `)` or a backtick.
    ///
    /// # Returns
    /// True when the closer was found.
    fn nested(&mut self, closer: Closer) -> bool {
        let saved = (self.next, self.target, self.trailing);
        let depth = self.frames.len();
        self.next = Next::Command;
        self.target = None;
        self.trailing = false;
        let closed = self.list(closer);
        if !closed || self.trailing || self.frames.len() > depth {
            self.open = true;
        }
        self.frames.truncate(depth);
        (self.next, self.target, self.trailing) = saved;
        closed
    }

    /// Skips to the end of a `$'…'` string, honoring backslash escapes.
    fn ansi_quoted(&mut self) {
        self.pos += 1;
        loop {
            match self.peek() {
                None => {
                    self.open = true;
                    return;
                }
                Some('\\') => {
                    self.pos += 1;
                    if let Some(character) = self.peek() {
                        self.pos += character.len_utf8();
                    }
                }
                Some('\'') => {
                    self.pos += 1;
                    return;
                }
                Some(character) => self.pos += character.len_utf8(),
            }
        }
    }

    /// Skips from an opening bracket to its matching close, stepping over quotes and escapes.
    ///
    /// # Arguments
    /// * `open` - The opening character, at the current position.
    /// * `close` - The closing character.
    fn balanced(&mut self, open: char, close: char) {
        let mut depth = 0usize;
        while let Some(character) = self.peek() {
            self.pos += character.len_utf8();
            match character {
                '\\' => {
                    if let Some(escaped) = self.peek() {
                        self.pos += escaped.len_utf8();
                    }
                }
                '\'' | '"' => {
                    let Some(length) = self.rest().find(character) else {
                        break;
                    };
                    self.pos += length + 1;
                }
                _ if character == open => depth += 1,
                _ if character == close => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
        self.pos = self.text.len();
        self.open = true;
    }

    /// Paints a word by what it is in its position.
    ///
    /// # Arguments
    /// * `word` - The word.
    fn classify(&mut self, word: Word) {
        if let Some(target) = self.target.take() {
            self.redirect_target(word, target);
            return;
        }
        self.trailing = false;
        if self.case_word(&word) {
            return;
        }
        let name = word.literal.clone().unwrap_or_default();
        let bare = self.bare(&word).is_some();
        let reserved = bare && RESERVED_WORDS.contains(&name.as_str());
        let command = matches!(self.next, Next::Command | Next::Precommand);
        if command
            && self.frames.last() == Some(&Frame::Block("for"))
            && !(reserved && name == "do")
        {
            self.frames.pop();
        }
        match self.next {
            Next::Command | Next::Precommand if reserved => self.keyword(word.range, &name),
            Next::Command => self.command_word(word, false),
            Next::Precommand => self.command_word(word, true),
            Next::LoopName => {
                self.paint(&word, SpanKind::Assignment);
                self.next = Next::LoopIn;
            }
            Next::LoopIn if bare && name == "in" => {
                self.push(SpanKind::Keyword, word.range);
                self.next = Next::Argument;
            }
            Next::FunctionName => {
                self.paint(&word, SpanKind::Function);
                self.function_definition();
                self.next = Next::Command;
                self.trailing = true;
            }
            Next::LoopIn | Next::Argument
                if self.dialect.zsh
                    && bare
                    && name == "}"
                    && self.frames.last() == Some(&Frame::Group('{')) =>
            {
                self.keyword(word.range, &name);
            }
            Next::LoopIn | Next::Argument => {
                let kind = if self.text[word.range.clone()].starts_with('-') {
                    SpanKind::Option
                } else {
                    SpanKind::Argument
                };
                self.paint(&word, kind);
            }
        }
    }

    /// Returns a word's text when it has no quotes, escapes or expansions.
    ///
    /// # Arguments
    /// * `word` - The word.
    ///
    /// # Returns
    /// The text, or `None` when any part of it is quoted or expanded.
    fn bare<'w>(&self, word: &'w Word) -> Option<&'w str> {
        word.literal
            .as_deref()
            .filter(|literal| *literal == &self.text[word.range.clone()])
    }

    /// Paints the word after a redirection, recording heredoc delimiters.
    ///
    /// # Arguments
    /// * `word` - The file name or delimiter.
    /// * `target` - What the redirection expects.
    fn redirect_target(&mut self, word: Word, target: Target) {
        match target {
            Target::File => self.paint(&word, SpanKind::Argument),
            Target::Delimiter(strip) => {
                let delimiter = word.literal.clone().unwrap_or_else(|| {
                    self.text[word.range.clone()].replace(['\'', '"', '\\'], "")
                });
                self.heredocs.push((delimiter, strip));
                self.spans
                    .retain(|span| !contains(&word.range, &span.range));
                self.push(SpanKind::Heredoc, word.range);
            }
        }
    }

    /// Handles words inside `case … in … esac` that are not commands.
    ///
    /// # Arguments
    /// * `word` - The word.
    ///
    /// # Returns
    /// True when the word was the subject, `in`, a pattern or `esac`.
    fn case_word(&mut self, word: &Word) -> bool {
        let Some(Frame::Case(part)) = self.frames.last().copied() else {
            return false;
        };
        let bare = self.bare(word);
        match part {
            CasePart::Subject => {
                self.paint(word, SpanKind::Argument);
                self.set_top(Frame::Case(CasePart::In));
            }
            CasePart::In => {
                match bare {
                    Some("in") => self.push(SpanKind::Keyword, word.range.clone()),
                    _ => self.paint(word, SpanKind::Argument),
                }
                self.set_top(Frame::Case(CasePart::Pattern));
            }
            CasePart::Pattern if bare == Some("esac") => {
                self.push(SpanKind::Keyword, word.range.clone());
                self.frames.pop();
                self.next = Next::Argument;
            }
            CasePart::Pattern => self.paint(word, SpanKind::Argument),
            CasePart::Body => return false,
        }
        true
    }

    /// Paints a reserved word and opens or closes the construct it belongs to.
    ///
    /// # Arguments
    /// * `range` - The word.
    /// * `name` - The reserved word.
    fn keyword(&mut self, range: Range<usize>, name: &str) {
        self.push(SpanKind::Keyword, range);
        self.next = Next::Command;
        let top = self.frames.last().copied();
        match name {
            "if" => self.frames.push(Frame::Block("fi")),
            "while" | "until" => self.frames.push(Frame::Block("do")),
            "for" | "select" => {
                self.frames.push(Frame::Block("for"));
                self.next = Next::LoopName;
            }
            "do" if matches!(top, Some(Frame::Block("do" | "for"))) => {
                self.set_top(Frame::Block("done"));
            }
            "{" => self.frames.push(Frame::Group('{')),
            "[[" => self.frames.push(Frame::Condition),
            "case" => {
                self.frames.push(Frame::Case(CasePart::Subject));
                self.next = Next::Argument;
            }
            "fi" | "done" | "}" | "esac" => {
                let expected = match name {
                    "fi" => Frame::Block("fi"),
                    "done" => Frame::Block("done"),
                    "}" => Frame::Group('{'),
                    _ => Frame::Case(CasePart::Body),
                };
                if top == Some(expected) {
                    self.frames.pop();
                }
                self.next = Next::Argument;
            }
            "function" => self.next = Next::FunctionName,
            "in" => self.next = Next::Argument,
            _ => {}
        }
    }

    /// Paints a word in command position: an assignment, a function definition or a command.
    ///
    /// # Arguments
    /// * `word` - The word.
    /// * `after_precommand` - True after `sudo`, `env` and similar, where options end the search.
    fn command_word(&mut self, word: Word, after_precommand: bool) {
        let raw = &self.text[word.range.clone()];
        if let Some(equals) = assignment(raw) {
            let name_end = word.range.start + equals + 1;
            self.push(SpanKind::Assignment, word.range.start..name_end);
            let value = Word {
                range: name_end..word.range.end,
                covered: word.covered,
                literal: None,
            };
            self.paint(&value, SpanKind::Argument);
            return;
        }
        if after_precommand && raw.starts_with('-') {
            self.paint(&word, SpanKind::Option);
            self.next = Next::Argument;
            return;
        }
        if self.function_definition() {
            self.paint(&word, SpanKind::Function);
            self.next = Next::Command;
            self.trailing = true;
            return;
        }
        self.paint(&word, SpanKind::Command);
        self.next = match word.literal.as_deref() {
            Some(name) if PRECOMMANDS.contains(&name) => Next::Precommand,
            _ => Next::Argument,
        };
        self.commands.push(CommandWord {
            range: word.range,
            name: word.literal,
        });
    }

    /// Consumes `()` after a word when it defines a function.
    ///
    /// # Returns
    /// True when `()` followed.
    fn function_definition(&mut self) -> bool {
        let rest = self.rest();
        let open = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if !rest[open..].starts_with('(') {
            return false;
        }
        let inner = &rest[open + 1..];
        let close = inner.len() - inner.trim_start_matches([' ', '\t']).len();
        if !inner[close..].starts_with(')') {
            return false;
        }
        let start = self.pos + open;
        self.pos = start + 1 + close + 1;
        self.push(SpanKind::Operator, start..self.pos);
        true
    }

    /// Ends a line: pending heredoc bodies follow, and a new command may start.
    fn newline(&mut self) {
        self.pos += 1;
        while !self.heredocs.is_empty() && self.pos < self.text.len() {
            self.heredoc_body();
        }
        self.target = None;
        if self.frames.last() == Some(&Frame::Case(CasePart::Subject)) {
            self.frames.pop();
        }
        if !self.in_pattern() {
            self.next = Next::Command;
        }
    }

    /// Reads the lines of the oldest pending heredoc up to its delimiter.
    fn heredoc_body(&mut self) {
        let (delimiter, strip) = self.heredocs[0].clone();
        let start = self.pos;
        while self.pos < self.text.len() {
            let end = self.text[self.pos..]
                .find('\n')
                .map_or(self.text.len(), |index| self.pos + index);
            let line = &self.text[self.pos..end];
            let line = if strip {
                line.trim_start_matches('\t')
            } else {
                line
            };
            let done = line == delimiter;
            self.pos = (end + 1).min(self.text.len());
            if done {
                self.heredocs.remove(0);
                break;
            }
        }
        self.push(SpanKind::Heredoc, start..self.pos);
    }

    /// Paints a comment up to the end of the line.
    fn comment(&mut self) {
        let start = self.pos;
        self.pos = self.text[start..]
            .find('\n')
            .map_or(self.text.len(), |index| start + index);
        self.push(SpanKind::Comment, start..self.pos);
    }

    /// Skips spaces, tabs and backslash-newline joins between words.
    fn skip_blanks(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t') => self.pos += 1,
                Some('\\') if self.rest()[1..].starts_with('\n') => self.pos += 2,
                Some('\\') if self.rest().len() == 1 => {
                    self.pos += 1;
                    self.trailing = true;
                }
                _ => return,
            }
        }
    }

    /// Paints the parts of a word that no quote or expansion painted.
    ///
    /// # Arguments
    /// * `word` - The word.
    /// * `kind` - The kind for the unpainted parts.
    fn paint(&mut self, word: &Word, kind: SpanKind) {
        let mut at = word.range.start;
        for range in &word.covered {
            if range.start > at {
                self.push(kind, at..range.start);
            }
            at = at.max(range.end);
        }
        if at < word.range.end {
            self.push(kind, at..word.range.end);
        }
    }

    /// Records a span.
    ///
    /// # Arguments
    /// * `kind` - What the text is.
    /// * `range` - Where it is.
    fn push(&mut self, kind: SpanKind, range: Range<usize>) {
        self.spans.push(Span { kind, range });
    }

    /// Replaces the innermost frame.
    ///
    /// # Arguments
    /// * `frame` - The new frame.
    fn set_top(&mut self, frame: Frame) {
        if let Some(top) = self.frames.last_mut() {
            *top = frame;
        }
    }

    /// Tells whether words are case patterns here.
    ///
    /// # Returns
    /// True between `case` and the pattern's `)`.
    fn in_pattern(&self) -> bool {
        matches!(
            self.frames.last(),
            Some(Frame::Case(
                CasePart::Pattern | CasePart::In | CasePart::Subject
            ))
        )
    }

    /// Returns the character at the current position.
    ///
    /// # Returns
    /// The character, or `None` at the end.
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Returns the text from the current position.
    ///
    /// # Returns
    /// The unread text.
    fn rest(&self) -> &str {
        &self.text[self.pos..]
    }
}

/// Appends a character to a word's unquoted text unless an expansion already cleared it.
///
/// # Arguments
/// * `literal` - The unquoted text.
/// * `character` - The character.
fn append(literal: &mut Option<String>, character: char) {
    if let Some(text) = literal.as_mut() {
        text.push(character);
    }
}

/// Finds the `=` of a `NAME=value` or `NAME+=value` assignment.
///
/// # Arguments
/// * `raw` - The word as typed.
///
/// # Returns
/// The byte index of `=`, when the word is an assignment.
fn assignment(raw: &str) -> Option<usize> {
    let equals = raw.find('=')?;
    let name = raw[..equals].strip_suffix('+').unwrap_or(&raw[..equals]);
    let mut characters = name.chars();
    let first = characters.next()?;
    let valid = (first.is_ascii_alphabetic() || first == '_')
        && characters.all(|c| c.is_ascii_alphanumeric() || c == '_');
    valid.then_some(equals)
}

/// Tells whether one range lies inside another.
///
/// # Arguments
/// * `outer` - The containing range.
/// * `inner` - The contained range.
///
/// # Returns
/// True when `inner` is within `outer`.
fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    inner.start >= outer.start && inner.end <= outer.end
}
