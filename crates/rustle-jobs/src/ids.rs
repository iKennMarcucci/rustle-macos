use std::fmt;

const UID_BYTES: usize = 16;

macro_rules! uid {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; UID_BYTES]);

        impl $name {
            /// Wraps 16 random bytes.
            ///
            /// # Arguments
            /// * `bytes` - Bytes from a secure random source.
            ///
            /// # Returns
            /// The id.
            pub fn from_bytes(bytes: [u8; UID_BYTES]) -> Self {
                Self(bytes)
            }

            /// Reads an id from its 32 lowercase hex characters.
            ///
            /// # Arguments
            /// * `text` - The hex form.
            ///
            /// # Returns
            /// The id, or `None` for any other text.
            pub fn parse(text: &str) -> Option<Self> {
                parse_hex(text).map(Self)
            }
        }

        impl fmt::Display for $name {
            /// Formats the id as 32 lowercase hex characters.
            ///
            /// # Arguments
            /// * `f` - The formatter.
            ///
            /// # Errors
            /// Propagates formatter errors.
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
            }
        }
    };
}

uid!(JobUid);
uid!(RunUid);

/// Decodes 32 lowercase hex characters into 16 bytes.
///
/// # Arguments
/// * `text` - The hex form.
///
/// # Returns
/// The bytes, or `None` for any other text.
fn parse_hex(text: &str) -> Option<[u8; UID_BYTES]> {
    let bytes = text.as_bytes();
    if bytes.len() != UID_BYTES * 2 {
        return None;
    }
    let mut out = [0u8; UID_BYTES];
    for (index, [high, low]) in bytes.as_chunks::<2>().0.iter().enumerate() {
        out[index] = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(out)
}

/// Decodes one lowercase hex digit.
///
/// # Arguments
/// * `byte` - An ASCII byte.
///
/// # Returns
/// Its value, or `None` when it is not `0-9` or `a-f`.
fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_hex_and_reject_other_text() {
        let mut bytes = [0u8; UID_BYTES];
        bytes[0] = 0xab;
        bytes[15] = 0x01;
        let uid = JobUid::from_bytes(bytes);
        let text = uid.to_string();
        assert_eq!(text, "ab000000000000000000000000000001");
        assert_eq!(JobUid::parse(&text), Some(uid));
        assert_eq!(RunUid::parse(&text), Some(RunUid::from_bytes(bytes)));
        assert_eq!(JobUid::parse("AB000000000000000000000000000001"), None);
        assert_eq!(JobUid::parse("ab"), None);
    }
}
