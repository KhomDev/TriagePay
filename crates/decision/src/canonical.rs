//! Deterministic JSON canonicalization.
//!
//! The bytes an ed25519 signature covers are a canonical JSON rendering:
//!
//! - object keys sorted by Unicode code point (Rust's `str` ordering),
//! - no insignificant whitespace,
//! - strings escaped exactly as `serde_json` escapes them,
//! - integers only. A floating-point number is rejected, because two JSON
//!   encoders can disagree on the shortest round-trip form of one `f64`
//!   and because this profile never needs one: money is an integer atomic
//!   amount, a timestamp is an integer, a count is an integer.
//!
//! Two different parse trees that describe the same record render to the
//! same bytes, so a third party can re-canonicalize a record it received
//! and compare (or verify) without depending on key order or whitespace.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// A value that cannot be canonicalized under this profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalError {
    /// A floating-point number appears anywhere in the tree.
    Float,
}

impl std::fmt::Display for CanonicalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CanonicalError::Float => {
                f.write_str("floating-point numbers are not allowed in a decision record")
            }
        }
    }
}

impl std::error::Error for CanonicalError {}

/// SHA-256 of `bytes`, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::hex::encode(Sha256::digest(bytes).as_slice())
}

/// Canonical JSON bytes of a value.
pub fn canonical_bytes(value: &Value) -> Result<Vec<u8>, CanonicalError> {
    let mut out = String::new();
    write_value(&mut out, value)?;
    Ok(out.into_bytes())
}

/// SHA-256 of the canonical JSON bytes of a value, lowercase hex.
pub fn digest(value: &Value) -> Result<String, CanonicalError> {
    Ok(sha256_hex(&canonical_bytes(value)?))
}

fn write_value(out: &mut String, value: &Value) -> Result<(), CanonicalError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if let Some(unsigned) = number.as_u64() {
                out.push_str(&unsigned.to_string());
            } else if let Some(signed) = number.as_i64() {
                out.push_str(&signed.to_string());
            } else {
                // `serde_json::Number` holds either an integer or an f64;
                // every remaining case is the float form.
                return Err(CanonicalError::Float);
            }
        }
        Value::String(text) => {
            // `serde_json::to_string` on a `&str` writes one JSON string
            // with the minimal required escapes.
            let quoted = serde_json::to_string(text).expect("a string always serializes");
            out.push_str(&quoted);
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(out, item)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let quoted = serde_json::to_string(key).expect("a string always serializes");
                out.push_str(&quoted);
                out.push(':');
                write_value(out, &map[key])?;
            }
            out.push('}');
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_order_does_not_change_the_bytes() {
        let first = json!({"b": 2, "a": {"d": 4, "c": 3}});
        let second = json!({"a": {"c": 3, "d": 4}, "b": 2});
        assert_eq!(
            canonical_bytes(&first).expect("canonical"),
            canonical_bytes(&second).expect("canonical")
        );
        assert_eq!(
            String::from_utf8(canonical_bytes(&first).unwrap()).unwrap(),
            r#"{"a":{"c":3,"d":4},"b":2}"#
        );
    }

    #[test]
    fn whitespace_in_the_source_text_is_not_significant() {
        let parsed: Value = serde_json::from_str("{\n  \"a\" : 1\n}").expect("json");
        assert_eq!(
            String::from_utf8(canonical_bytes(&parsed).unwrap()).unwrap(),
            r#"{"a":1}"#
        );
    }

    #[test]
    fn floats_are_rejected_anywhere_in_the_tree() {
        let value = json!({"a": [1, {"b": 1.5}]});
        assert_eq!(canonical_bytes(&value), Err(CanonicalError::Float));
    }

    #[test]
    fn negative_and_large_integers_are_exact() {
        let value = json!({"min": -9223372036854775808i64, "max": 18446744073709551615u64});
        let text = String::from_utf8(canonical_bytes(&value).unwrap()).unwrap();
        assert!(text.contains("-9223372036854775808"));
        assert!(text.contains("18446744073709551615"));
    }

    #[test]
    fn strings_are_escaped_and_stable() {
        let value = json!({"quote": "a\"b", "newline": "a\nb", "unicode": "é"});
        let bytes = canonical_bytes(&value).expect("canonical");
        let again = canonical_bytes(&serde_json::from_slice::<Value>(&bytes).unwrap()).unwrap();
        assert_eq!(bytes, again);
    }

    #[test]
    fn digest_is_the_sha256_of_the_canonical_bytes() {
        let value = json!({"a": 1});
        let bytes = canonical_bytes(&value).unwrap();
        assert_eq!(digest(&value).unwrap(), sha256_hex(&bytes));
    }
}
