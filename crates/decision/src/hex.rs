//! Lowercase hexadecimal for the record's byte fields.
//!
//! Kept local (no dependency) because the profile fixes the encoding:
//! lowercase ASCII, no `0x` prefix, an even number of digits. A decoder
//! that accepted upper case or a prefix would let two encodings of one key
//! or signature be treated as equal; this one does not.

use std::fmt;

/// Encode bytes as lowercase hex.
pub fn encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// A malformed hex string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HexError;

impl fmt::Display for HexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not lowercase hexadecimal")
    }
}

impl std::error::Error for HexError {}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// Decode lowercase hex. Rejects upper case, whitespace and a prefix.
pub fn decode(text: &str) -> Result<Vec<u8>, HexError> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(HexError);
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let (Some(high), Some(low)) = (nibble(pair[0]), nibble(pair[1])) else {
            return Err(HexError);
        };
        out.push((high << 4) | low);
    }
    Ok(out)
}

/// Decode exactly `N` bytes of lowercase hex.
pub fn decode_array<const N: usize>(text: &str) -> Result<[u8; N], HexError> {
    let bytes = decode(text)?;
    bytes.try_into().map_err(|_| HexError)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_byte_value() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(decode(&encode(&bytes)).expect("decodes"), bytes);
    }

    #[test]
    fn rejects_non_canonical_input() {
        assert_eq!(decode("0A"), Err(HexError));
        assert_eq!(decode("0x0a"), Err(HexError));
        assert_eq!(decode("0a "), Err(HexError));
        assert_eq!(decode("abc"), Err(HexError));
        assert_eq!(decode(""), Ok(Vec::new()));
    }

    #[test]
    fn fixed_width_decoder_rejects_the_wrong_length() {
        assert!(decode_array::<4>("00ff00ff").is_ok());
        assert!(decode_array::<4>("00ff").is_err());
    }
}
