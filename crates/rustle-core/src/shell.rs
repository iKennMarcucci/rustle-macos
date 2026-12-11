pub const MARKER_CODE: &str = "7777";
pub const NONCE_VARIABLE: &str = "RUSTLE_NONCE";
pub const NONCE_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkerKind {
    Ready,
    EditorReady,
    CommandStart,
    LateStart,
    CommandEnd,
    State,
    Metadata,
    Clear,
}

const CODES: [(MarkerKind, u8); 8] = [
    (MarkerKind::Ready, b'R'),
    (MarkerKind::EditorReady, b'B'),
    (MarkerKind::CommandStart, b'C'),
    (MarkerKind::LateStart, b'E'),
    (MarkerKind::CommandEnd, b'D'),
    (MarkerKind::State, b'P'),
    (MarkerKind::Metadata, b'M'),
    (MarkerKind::Clear, b'L'),
];

impl MarkerKind {
    /// Returns the letter that identifies the marker on the wire.
    ///
    /// # Returns
    /// The ASCII code letter.
    pub fn code(self) -> u8 {
        CODES
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or(b'?', |(_, code)| *code)
    }

    /// Parses the code letter of a marker.
    ///
    /// # Arguments
    /// * `code` - The marker's kind parameter.
    ///
    /// # Returns
    /// The kind, or `None` for unknown codes.
    pub fn from_code(code: &[u8]) -> Option<Self> {
        let [letter] = code else {
            return None;
        };
        CODES
            .iter()
            .find(|(_, candidate)| candidate == letter)
            .map(|(kind, _)| *kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellMarker {
    pub kind: MarkerKind,
    pub payload: Vec<u8>,
}

impl ShellMarker {
    /// Reads the payload as text, replacing invalid UTF-8.
    ///
    /// # Returns
    /// The payload text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.payload).into_owned()
    }

    /// Reads the payload of a command-end marker as an exit status.
    ///
    /// # Returns
    /// The status, or `None` when the payload is not a number.
    pub fn exit_code(&self) -> Option<i32> {
        std::str::from_utf8(&self.payload).ok()?.trim().parse().ok()
    }
}

/// Encodes bytes as lowercase hexadecimal.
///
/// # Arguments
/// * `bytes` - The bytes to encode.
///
/// # Returns
/// Two hex digits per byte.
pub fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    text
}

/// Decodes hexadecimal text in either case.
///
/// # Arguments
/// * `text` - The hex digits.
///
/// # Returns
/// The bytes, or `None` for an odd length or a non-hex character.
pub fn decode_hex(text: &[u8]) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|[high, low]| Some(hex_value(*high)? << 4 | hex_value(*low)?))
        .collect()
}

/// Converts one hex digit to its value.
///
/// # Arguments
/// * `digit` - An ASCII hex digit.
///
/// # Returns
/// The value 0–15, or `None` when it is not a hex digit.
fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// Builds the wire form of a marker, as the shell integration prints it.
///
/// # Arguments
/// * `nonce` - The session nonce.
/// * `kind` - The marker kind.
/// * `payload` - The raw payload bytes.
///
/// # Returns
/// `ESC ] 7777 ; nonce ; kind ; hex BEL`.
pub fn encode_marker(nonce: &str, kind: MarkerKind, payload: &[u8]) -> Vec<u8> {
    let mut bytes = format!("\x1b]{MARKER_CODE};{nonce};").into_bytes();
    bytes.push(kind.code());
    bytes.push(b';');
    bytes.extend_from_slice(encode_hex(payload).as_bytes());
    bytes.push(0x07);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_every_byte() {
        let bytes: Vec<u8> = (0..=255).collect();
        let text = encode_hex(&bytes);
        assert_eq!(&text[..6], "000102");
        assert_eq!(decode_hex(text.as_bytes()), Some(bytes));
        assert_eq!(decode_hex(b"C3A9"), Some(vec![0xC3, 0xA9]));
        assert_eq!(decode_hex(b""), Some(Vec::new()));
    }

    #[test]
    fn hex_rejects_bad_input() {
        assert_eq!(decode_hex(b"abc"), None);
        assert_eq!(decode_hex(b"zz"), None);
    }

    #[test]
    fn codes_round_trip() {
        for (kind, code) in CODES {
            assert_eq!(kind.code(), code);
            assert_eq!(MarkerKind::from_code(&[code]), Some(kind));
        }
        assert_eq!(MarkerKind::from_code(b"X"), None);
        assert_eq!(MarkerKind::from_code(b"RR"), None);
    }

    #[test]
    fn payload_accessors() {
        let marker = ShellMarker {
            kind: MarkerKind::CommandEnd,
            payload: b"127".to_vec(),
        };
        assert_eq!(marker.exit_code(), Some(127));
        assert_eq!(marker.text(), "127");
        assert_eq!(
            encode_marker("ab", MarkerKind::State, b"/t"),
            b"\x1b]7777;ab;P;2f74\x07".to_vec()
        );
    }
}
