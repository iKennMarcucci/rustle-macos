use alacritty_terminal::vte::{Parser, Perform};
use rustle_core::shell::{MARKER_CODE, MarkerKind, ShellMarker, decode_hex};

struct Matcher {
    nonce: Vec<u8>,
    found: Option<ShellMarker>,
    foreign: usize,
}

impl Perform for Matcher {
    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        let [code, nonce, kind, payload @ ..] = params else {
            return;
        };
        if *code != MARKER_CODE.as_bytes() {
            return;
        }
        let marker = MarkerKind::from_code(kind)
            .zip(decode_hex(payload.first().copied().unwrap_or_default()));
        match marker {
            Some((kind, payload)) if *nonce == self.nonce.as_slice() => {
                self.found = Some(ShellMarker { kind, payload });
            }
            _ => self.foreign += 1,
        }
    }

    fn terminated(&self) -> bool {
        self.found.is_some()
    }
}

pub(crate) struct MarkerScanner {
    parser: Parser,
    matcher: Matcher,
}

impl MarkerScanner {
    /// Creates a scanner that accepts only markers carrying the session nonce.
    ///
    /// # Arguments
    /// * `nonce` - The nonce given to the shell.
    ///
    /// # Returns
    /// The scanner in the ground state.
    pub fn new(nonce: &str) -> Self {
        Self {
            parser: Parser::new(),
            matcher: Matcher {
                nonce: nonce.as_bytes().to_vec(),
                found: None,
                foreign: 0,
            },
        }
    }

    /// Splits output right after each accepted marker, using the same grammar as the terminal.
    ///
    /// # Arguments
    /// * `bytes` - Output that does not end inside a UTF-8 character.
    /// * `sink` - Receives each slice in order, with the marker that ends it, if any.
    pub fn split(&mut self, mut bytes: &[u8], mut sink: impl FnMut(&[u8], Option<ShellMarker>)) {
        while !bytes.is_empty() {
            let read = self
                .parser
                .advance_until_terminated(&mut self.matcher, bytes)
                .max(1)
                .min(bytes.len());
            let (head, rest) = bytes.split_at(read);
            sink(head, self.matcher.found.take());
            bytes = rest;
        }
    }

    /// Counts markers ignored for a wrong nonce or a malformed payload.
    ///
    /// # Returns
    /// The number of rejected markers since creation.
    pub fn foreign(&self) -> usize {
        self.matcher.foreign
    }
}
