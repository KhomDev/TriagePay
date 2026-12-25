pub mod callers;
pub mod chain;
pub mod error;
pub mod event;
pub mod journal;
pub mod persistent;
pub mod projection;
pub mod sqlite;

pub use callers::{CallerRecord, CallerTable, MemoryCallers};
pub use chain::{ChainHead, GENESIS_HASH};
pub use error::StoreError;
pub use event::LedgerEvent;
pub use journal::{LedgerStore, MemoryStore, SnapshotRow, StoredEvent};
pub use persistent::{IdempotencyOutcome, OpenOptions, OpenReport, PersistentLedger};
pub use projection::{
    AccountImage, IdempotencyEntry, IntentImage, IntentState, JobImage, Projection,
};
pub use sqlite::SqliteStore;

pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn from_hex32(text: &str) -> Option<[u8; 32]> {
    let raw = text.as_bytes();
    if raw.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in raw.chunks(2).enumerate() {
        let hi = hex_val(pair[0])?;
        let lo = hex_val(pair[1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let bytes = sha256(b"abc");
        let text = to_hex(&bytes);
        assert_eq!(
            text,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(from_hex32(&text), Some(bytes));
        assert_eq!(from_hex32("zz"), None);
        assert_eq!(from_hex32(&"g".repeat(64)), None);
    }
}
