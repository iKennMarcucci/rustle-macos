const MAX_CARRY: usize = 3;

/// Measures the incomplete UTF-8 sequence at the end of a buffer.
///
/// # Arguments
/// * `bytes` - The buffer to inspect.
///
/// # Returns
/// How many trailing bytes start a character that is still missing continuation bytes.
pub(crate) fn incomplete_tail(bytes: &[u8]) -> usize {
    let len = bytes.len();
    let floor = len.saturating_sub(MAX_CARRY);
    for index in (floor..len).rev() {
        let byte = bytes[index];
        if byte & 0xC0 == 0x80 {
            continue;
        }
        let needed = match byte {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        return if needed > len - index { len - index } else { 0 };
    }
    0
}

/// Measures how many leading continuation bytes complete a carried character.
///
/// # Arguments
/// * `carry` - The incomplete sequence kept from the previous read.
/// * `bytes` - The new read.
///
/// # Returns
/// The number of bytes of `bytes` that belong to the carried character.
pub(crate) fn completion_len(carry: &[u8], bytes: &[u8]) -> usize {
    let needed: usize = match carry.first() {
        Some(0xC2..=0xDF) => 2,
        Some(0xE0..=0xEF) => 3,
        Some(0xF0..=0xF4) => 4,
        _ => return 0,
    };
    let missing = needed.saturating_sub(carry.len());
    bytes
        .iter()
        .take(missing)
        .take_while(|byte| *byte & 0xC0 == 0x80)
        .count()
}

#[derive(Debug, Default)]
pub(crate) struct Utf8Carry {
    bytes: Vec<u8>,
}

impl Utf8Carry {
    /// Splits a read into the parts that are safe to parse now.
    ///
    /// # Arguments
    /// * `bytes` - The new read.
    /// * `sink` - Receives, in order, each slice that ends on a character boundary.
    pub fn split(&mut self, mut bytes: &[u8], mut sink: impl FnMut(&[u8])) {
        if !self.bytes.is_empty() {
            let taken = completion_len(&self.bytes, bytes);
            self.bytes.extend_from_slice(&bytes[..taken]);
            bytes = &bytes[taken..];
            if incomplete_tail(&self.bytes) > 0 && bytes.is_empty() {
                return;
            }
            sink(&self.bytes);
            self.bytes.clear();
        }
        let tail = incomplete_tail(bytes);
        let (ready, rest) = bytes.split_at(bytes.len() - tail);
        if !ready.is_empty() {
            sink(ready);
        }
        self.bytes.extend_from_slice(rest);
    }

    /// Releases the carried bytes, used when the stream ends.
    ///
    /// # Returns
    /// The incomplete sequence, possibly empty.
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(carry: &mut Utf8Carry, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut parts = Vec::new();
        carry.split(bytes, |part| parts.push(part.to_vec()));
        parts
    }

    #[test]
    fn tail_detection() {
        assert_eq!(incomplete_tail(b"abc"), 0);
        assert_eq!(incomplete_tail("é".as_bytes()), 0);
        assert_eq!(incomplete_tail(&"é".as_bytes()[..1]), 1);
        assert_eq!(incomplete_tail(&"€".as_bytes()[..2]), 2);
        assert_eq!(incomplete_tail(&"🦀".as_bytes()[..3]), 3);
        assert_eq!(incomplete_tail(&[b'a', 0x80]), 0);
        assert_eq!(incomplete_tail(&[0xFF]), 0);
    }

    #[test]
    fn every_split_point_reassembles_the_text() {
        let text = "añ€🦀z\u{301}ü";
        let bytes = text.as_bytes();
        for cut in 0..=bytes.len() {
            for second in cut..=bytes.len() {
                let mut carry = Utf8Carry::default();
                let mut output = Vec::new();
                for chunk in [&bytes[..cut], &bytes[cut..second], &bytes[second..]] {
                    for part in collect(&mut carry, chunk) {
                        assert!(
                            std::str::from_utf8(&part).is_ok(),
                            "split mid-char at {cut}/{second}"
                        );
                        output.extend(part);
                    }
                }
                output.extend(carry.take());
                assert_eq!(output, bytes);
            }
        }
    }

    #[test]
    fn single_byte_reads_of_a_four_byte_char() {
        let mut carry = Utf8Carry::default();
        let bytes = "🦀".as_bytes();
        for byte in &bytes[..3] {
            assert!(collect(&mut carry, &[*byte]).is_empty());
        }
        assert_eq!(collect(&mut carry, &bytes[3..]), vec![bytes.to_vec()]);
    }

    #[test]
    fn invalid_continuation_flushes_the_carry() {
        let mut carry = Utf8Carry::default();
        assert!(collect(&mut carry, &[0xE2]).is_empty());
        assert_eq!(collect(&mut carry, b"x"), vec![vec![0xE2], b"x".to_vec()]);
        assert!(carry.take().is_empty());
    }
}
