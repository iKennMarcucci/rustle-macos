use std::ops::Range;

use rustle_term::Block;

const MASK: char = '*';
const AWS_PREFIXES: [&str; 2] = ["AKIA", "ASIA"];
const AWS_TAIL: usize = 16;
const GITHUB_PREFIXES: [&str; 5] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"];
const GITHUB_TAIL: usize = 30;
const GITHUB_PAT: &str = "github_pat_";
const GITHUB_PAT_TAIL: usize = 22;
const SLACK_PREFIXES: [&str; 5] = ["xoxb-", "xoxa-", "xoxp-", "xoxr-", "xoxs-"];
const SLACK_TAIL: usize = 10;
const JWT_HEAD: &str = "eyJ";
const BEARER: &str = "bearer";
const BEARER_TAIL: usize = 8;
const SCHEME_END: &str = "://";
const KEY_BEGIN: &str = "-----BEGIN ";
const KEY_END: &str = "-----END ";
const PRIVATE_KEY: &str = "PRIVATE KEY-----";
const SECRET_SUFFIXES: [&str; 8] = [
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "accesskey",
    "privatekey",
    "secretkey",
];
const SECRET_PAIRS: [(&str, &str); 4] = [
    ("api", "key"),
    ("access", "key"),
    ("private", "key"),
    ("secret", "key"),
];
const VALUE_STOPS: &[u8] = b"\"',;&)}";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Redactor {
    literals: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyLine {
    Normal,
    Body,
}

impl Redactor {
    /// Creates a redactor with the built-in matchers and the user's literal patterns.
    ///
    /// # Arguments
    /// * `literals` - Exact texts to hide wherever they appear; empty ones are ignored.
    ///
    /// # Returns
    /// The redactor.
    pub fn new(literals: Vec<String>) -> Self {
        Self {
            literals: literals
                .into_iter()
                .filter(|literal| !literal.is_empty())
                .collect(),
        }
    }

    /// Finds the secrets on one line.
    ///
    /// # Arguments
    /// * `line` - The text, without newlines.
    ///
    /// # Returns
    /// Sorted, non-overlapping byte ranges on character boundaries.
    pub fn ranges(&self, line: &str) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        prefixed_tokens(line, &mut found);
        jwts(line, &mut found);
        bearer_tokens(line, &mut found);
        url_passwords(line, &mut found);
        assignments(line, &mut found);
        for literal in &self.literals {
            found.extend(
                line.match_indices(literal.as_str())
                    .map(|(start, text)| start..start + text.len()),
            );
        }
        merge(found)
    }

    /// Hides the secrets in a text that may span several lines.
    ///
    /// # Arguments
    /// * `text` - The text.
    ///
    /// # Returns
    /// The text with every secret character replaced by `*`.
    pub fn text(&self, text: &str) -> String {
        let mut in_key = false;
        text.split('\n')
            .map(|line| match key_line(line, &mut in_key) {
                KeyLine::Body => mask_str(line, &whole(line)),
                KeyLine::Normal => mask_str(line, &self.ranges(line)),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Hides the secrets in a block's command, output lines and hyperlink targets.
    ///
    /// # Arguments
    /// * `block` - The block, changed in place.
    pub fn block(&self, block: &mut Block) {
        block.info.command = self.text(&block.info.command);
        let mut in_key = false;
        for line in &mut block.lines {
            let text = line.text().to_string();
            let ranges = match key_line(&text, &mut in_key) {
                KeyLine::Body => whole(&text),
                KeyLine::Normal => self.ranges(&text),
            };
            for range in ranges.into_iter().rev() {
                line.mask(range);
            }
            line.retain_hyperlinks(|target| self.ranges(target).is_empty());
        }
    }
}

/// Tracks private key blocks across lines.
///
/// # Arguments
/// * `line` - The line.
/// * `in_key` - True while inside a key block; updated.
///
/// # Returns
/// `Body` for a line inside the key, `Normal` otherwise (the BEGIN and END lines stay readable).
fn key_line(line: &str, in_key: &mut bool) -> KeyLine {
    if line.contains(KEY_BEGIN) && line.contains(PRIVATE_KEY) {
        *in_key = true;
        return KeyLine::Normal;
    }
    if *in_key {
        if line.contains(KEY_END) {
            *in_key = false;
            return KeyLine::Normal;
        }
        return KeyLine::Body;
    }
    KeyLine::Normal
}

/// Covers a whole line.
///
/// # Arguments
/// * `line` - The line.
///
/// # Returns
/// One range over all of its bytes.
fn whole(line: &str) -> Vec<Range<usize>> {
    std::iter::once(0..line.len()).collect()
}

/// Replaces the characters inside byte ranges with `*`.
///
/// # Arguments
/// * `text` - The text.
/// * `ranges` - Byte ranges to hide.
///
/// # Returns
/// The masked text, with the same number of characters.
fn mask_str(text: &str, ranges: &[Range<usize>]) -> String {
    if ranges.is_empty() {
        return text.to_string();
    }
    text.char_indices()
        .map(|(offset, ch)| {
            let end = offset + ch.len_utf8();
            let hidden = ranges
                .iter()
                .any(|range| end > range.start && offset < range.end);
            if hidden { MASK } else { ch }
        })
        .collect()
}

/// Sorts ranges and joins the ones that overlap or touch.
///
/// # Arguments
/// * `ranges` - Ranges in any order.
///
/// # Returns
/// Sorted disjoint ranges.
fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|range| range.start < range.end);
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Counts the bytes from `start` that pass a test.
///
/// # Arguments
/// * `bytes` - The text.
/// * `start` - Where to begin.
/// * `allowed` - The test.
///
/// # Returns
/// The length of the run.
fn run(bytes: &[u8], start: usize, allowed: impl Fn(u8) -> bool) -> usize {
    bytes.get(start..).map_or(0, |rest| {
        rest.iter().take_while(|byte| allowed(**byte)).count()
    })
}

/// Tells whether a token may start at a position: the byte before is not part of a word.
///
/// # Arguments
/// * `bytes` - The text.
/// * `start` - The position.
///
/// # Returns
/// True at the start or after a non-word byte.
fn word_start(bytes: &[u8], start: usize) -> bool {
    start == 0 || !is_word(bytes[start - 1])
}

/// Tells whether a byte belongs to an identifier-like word.
///
/// # Arguments
/// * `byte` - The byte.
///
/// # Returns
/// True for ASCII letters, digits and `_`.
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Tells whether a byte belongs to a base64url run.
///
/// # Arguments
/// * `byte` - The byte.
///
/// # Returns
/// True for letters, digits, `-` and `_`.
fn is_base64url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

/// Finds AWS key ids and GitHub and Slack tokens, which start with a fixed prefix.
///
/// # Arguments
/// * `line` - The text.
/// * `found` - Receives the ranges.
fn prefixed_tokens(line: &str, found: &mut Vec<Range<usize>>) {
    let bytes = line.as_bytes();
    for prefix in AWS_PREFIXES {
        for (start, _) in line.match_indices(prefix) {
            let tail = start + prefix.len();
            let length = run(bytes, tail, |byte| byte.is_ascii_alphanumeric());
            let upper = run(bytes, tail, |byte| {
                byte.is_ascii_uppercase() || byte.is_ascii_digit()
            });
            if word_start(bytes, start) && length == AWS_TAIL && upper == AWS_TAIL {
                found.push(start..tail + AWS_TAIL);
            }
        }
    }
    let tokens = GITHUB_PREFIXES
        .iter()
        .map(|prefix| (*prefix, GITHUB_TAIL))
        .chain([(GITHUB_PAT, GITHUB_PAT_TAIL)])
        .chain(SLACK_PREFIXES.iter().map(|prefix| (*prefix, SLACK_TAIL)));
    for (prefix, minimum) in tokens {
        for (start, _) in line.match_indices(prefix) {
            let tail = start + prefix.len();
            let length = run(bytes, tail, |byte| is_word(byte) || byte == b'-');
            if word_start(bytes, start) && length >= minimum {
                found.push(start..tail + length);
            }
        }
    }
}

/// Finds JSON web tokens: three base64url parts, the first two starting with `eyJ`.
///
/// # Arguments
/// * `line` - The text.
/// * `found` - Receives the ranges.
fn jwts(line: &str, found: &mut Vec<Range<usize>>) {
    let bytes = line.as_bytes();
    for (start, _) in line.match_indices(JWT_HEAD) {
        if start > 0 && is_base64url(bytes[start - 1]) {
            continue;
        }
        let header = start + run(bytes, start, is_base64url);
        if bytes.get(header) != Some(&b'.') || !line[header + 1..].starts_with(JWT_HEAD) {
            continue;
        }
        let payload = header + 1 + run(bytes, header + 1, is_base64url);
        if bytes.get(payload) != Some(&b'.') {
            continue;
        }
        let signature = run(bytes, payload + 1, is_base64url);
        if signature > 0 {
            found.push(start..payload + 1 + signature);
        }
    }
}

/// Finds the token after the word `Bearer`, in any case.
///
/// # Arguments
/// * `line` - The text.
/// * `found` - Receives the ranges.
fn bearer_tokens(line: &str, found: &mut Vec<Range<usize>>) {
    let bytes = line.as_bytes();
    let lower = line.to_ascii_lowercase();
    let token = |byte: u8| byte.is_ascii_alphanumeric() || b"._~+/=-".contains(&byte);
    for (start, _) in lower.match_indices(BEARER) {
        let after = start + BEARER.len();
        let spaces = run(bytes, after, |byte| byte == b' ');
        let length = run(bytes, after + spaces, token);
        if word_start(bytes, start) && spaces > 0 && length >= BEARER_TAIL {
            found.push(after + spaces..after + spaces + length);
        }
    }
}

/// Finds passwords written in URLs as `scheme://user:password@host`.
///
/// # Arguments
/// * `line` - The text.
/// * `found` - Receives the ranges.
fn url_passwords(line: &str, found: &mut Vec<Range<usize>>) {
    let bytes = line.as_bytes();
    for (start, _) in line.match_indices(SCHEME_END) {
        let authority = start + SCHEME_END.len();
        let length = run(bytes, authority, |byte| {
            !byte.is_ascii_whitespace() && !b"/?#\"'".contains(&byte)
        });
        let host = &line[authority..authority + length];
        let Some(at) = host.rfind('@') else {
            continue;
        };
        if let Some(colon) = host[..at].find(':')
            && colon + 1 < at
        {
            found.push(authority + colon + 1..authority + at);
        }
    }
}

/// Tells whether an assignment key names a secret, such as `DB_PASSWORD` or `apiKey`.
///
/// # Arguments
/// * `key` - The key text.
///
/// # Returns
/// True when a word ends in a secret word or two words form one.
fn secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(['_', '.', '-'])
        .filter(|word| !word.is_empty())
        .collect();
    words
        .iter()
        .any(|word| SECRET_SUFFIXES.iter().any(|suffix| word.ends_with(suffix)))
        || words
            .windows(2)
            .any(|pair| SECRET_PAIRS.contains(&(pair[0], pair[1])))
}

/// Finds values assigned to secret-looking keys: `key=value`, `key: value`, `"key": "value"`.
///
/// # Arguments
/// * `line` - The text.
/// * `found` - Receives the ranges.
fn assignments(line: &str, found: &mut Vec<Range<usize>>) {
    let bytes = line.as_bytes();
    for (separator, byte) in bytes.iter().enumerate() {
        if *byte != b'=' && *byte != b':' {
            continue;
        }
        let next = bytes.get(separator + 1).copied();
        let previous = separator.checked_sub(1).map(|index| bytes[index]);
        if next == Some(b'=') || previous.is_some_and(|byte| b"=!<>:".contains(&byte)) {
            continue;
        }
        if *byte == b':' && (next == Some(b'/') || next == Some(b':')) {
            continue;
        }
        let mut end = separator;
        while end > 0 && bytes[end - 1] == b' ' {
            end -= 1;
        }
        if end > 0 && (bytes[end - 1] == b'"' || bytes[end - 1] == b'\'') {
            end -= 1;
        }
        let mut begin = end;
        while begin > 0 && (is_word(bytes[begin - 1]) || b".-".contains(&bytes[begin - 1])) {
            begin -= 1;
        }
        if begin == end || !secret_key(&line[begin..end]) {
            continue;
        }
        let mut value = separator + 1 + run(bytes, separator + 1, |byte| byte == b' ');
        let quote = bytes
            .get(value)
            .copied()
            .filter(|byte| *byte == b'"' || *byte == b'\'');
        if quote.is_some() {
            value += 1;
        }
        let length = match quote {
            Some(quote) => run(bytes, value, |byte| byte != quote),
            None => run(bytes, value, |byte| {
                !byte.is_ascii_whitespace() && !VALUE_STOPS.contains(&byte)
            }),
        };
        if length > 0 && bytes[value] != b'$' {
            found.push(value..value + length);
        }
    }
}
