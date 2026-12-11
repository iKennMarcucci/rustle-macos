use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quote {
    Single,
    Double,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    pub range: Range<usize>,
    pub quote: Option<Quote>,
    pub redirect: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub words: Vec<Word>,
    pub current: Word,
}

#[derive(Default)]
struct Builder {
    text: String,
    start: Option<usize>,
    leading: Option<Quote>,
    open: Option<Quote>,
}

struct Splitter {
    words: Vec<Word>,
    word: Builder,
    redirect: bool,
    heredoc: bool,
}

impl Splitter {
    /// Starts the current word at an offset when none is open.
    ///
    /// # Arguments
    /// * `at` - The byte offset.
    fn begin(&mut self, at: usize) {
        if self.word.start.is_none() {
            self.word.start = Some(at);
        }
    }

    /// Closes the current word, if any, before an offset.
    ///
    /// # Arguments
    /// * `end` - The byte offset just past the word.
    fn finish(&mut self, end: usize) {
        let word = std::mem::take(&mut self.word);
        if let Some(start) = word.start {
            self.words.push(Word {
                text: word.text,
                range: start..end,
                quote: word.leading,
                redirect: std::mem::take(&mut self.redirect),
            });
        }
    }

    /// Forgets the words of the command that just ended.
    ///
    /// # Arguments
    /// * `end` - Where the separator starts.
    fn separate(&mut self, end: usize) {
        self.finish(end);
        self.words.clear();
        self.redirect = false;
    }
}

/// Splits the command being typed into shell words, up to the cursor.
///
/// # Arguments
/// * `text` - The editor text.
/// * `cursor` - The caret's byte offset.
/// * `comments` - Whether `#` starts a comment.
///
/// # Returns
/// The finished words of the current simple command and the word under the cursor, or `None` inside a comment or a heredoc body.
pub fn split(text: &str, cursor: usize, comments: bool) -> Option<Line> {
    let before = text.get(..cursor)?;
    let mut splitter = Splitter {
        words: Vec::new(),
        word: Builder::default(),
        redirect: false,
        heredoc: false,
    };
    let mut chars = before.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match splitter.word.open {
            Some(Quote::Single) => {
                if ch == '\'' {
                    splitter.word.open = None;
                } else {
                    splitter.word.text.push(ch);
                }
                continue;
            }
            Some(Quote::Double) => {
                match ch {
                    '"' => splitter.word.open = None,
                    '\\' => match chars.peek() {
                        Some(&(_, next @ ('"' | '\\' | '$' | '`'))) => {
                            splitter.word.text.push(next);
                            chars.next();
                        }
                        Some(&(_, '\n')) => {
                            chars.next();
                        }
                        _ => splitter.word.text.push('\\'),
                    },
                    _ => splitter.word.text.push(ch),
                }
                continue;
            }
            None => {}
        }
        match ch {
            ' ' | '\t' => splitter.finish(at),
            '\n' => {
                if splitter.heredoc {
                    return None;
                }
                splitter.separate(at);
            }
            ';' | '|' | '(' | ')' | '`' => splitter.separate(at),
            '&' if chars.peek().is_some_and(|&(_, next)| next == '>') => {
                splitter.finish(at);
                chars.next();
                if chars.peek().is_some_and(|&(_, next)| next == '>') {
                    chars.next();
                }
                splitter.redirect = true;
            }
            '&' => splitter.separate(at),
            '<' | '>' => {
                let digits = splitter.word.start.is_some()
                    && splitter.word.leading.is_none()
                    && !splitter.word.text.is_empty()
                    && splitter.word.text.bytes().all(|byte| byte.is_ascii_digit());
                if digits {
                    splitter.word = Builder::default();
                } else {
                    splitter.finish(at);
                }
                let mut here = false;
                while let Some(&(_, next)) = chars.peek() {
                    if !matches!(next, '<' | '>' | '&' | '|' | '-') {
                        break;
                    }
                    here |= ch == '<' && next == '<';
                    chars.next();
                }
                splitter.heredoc |= here;
                splitter.redirect = true;
            }
            '#' if comments && splitter.word.start.is_none() => return None,
            '\\' => {
                splitter.begin(at);
                match chars.next() {
                    Some((_, '\n')) => {}
                    Some((_, next)) => splitter.word.text.push(next),
                    None => {}
                }
            }
            '\'' | '"' => {
                let quote = if ch == '\'' {
                    Quote::Single
                } else {
                    Quote::Double
                };
                if splitter.word.start.is_none() {
                    splitter.word.leading = Some(quote);
                }
                splitter.begin(at);
                splitter.word.open = Some(quote);
            }
            '$' if matches!(chars.peek(), Some(&(_, '('))) => {
                chars.next();
                splitter.separate(at);
            }
            '$' if matches!(chars.peek(), Some(&(_, '\''))) => {
                chars.next();
                if splitter.word.start.is_none() {
                    splitter.word.leading = Some(Quote::Single);
                }
                splitter.begin(at);
                splitter.word.open = Some(Quote::Single);
            }
            _ => {
                splitter.begin(at);
                splitter.word.text.push(ch);
            }
        }
    }
    let word = std::mem::take(&mut splitter.word);
    let current = Word {
        text: word.text,
        range: word.start.unwrap_or(cursor)..cursor,
        quote: word.open.or(word.leading),
        redirect: splitter.redirect,
    };
    Some(Line {
        words: splitter.words,
        current,
    })
}
