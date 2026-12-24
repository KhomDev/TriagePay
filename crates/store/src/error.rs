use std::fmt;

use aps_core::CoreError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Core(CoreError),
    Backend(String),
    ChainBroken {
        seq: u64,
        reason: String,
    },
    Corrupt {
        seq: u64,
        reason: String,
    },
    ReplayDivergence {
        seq: u64,
        reason: String,
    },
    SnapshotMismatch {
        seq: u64,
        reason: String,
    },
    ConservationViolation(String),
    ProjectionMismatch(String),
    IdempotencyConflict(String),
    IllegalIntentTransition {
        intent: String,
        from: String,
        to: String,
    },
    Poisoned,
    Validation(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            StoreError::Core(err) => write!(f, "ledger: {err}"),
            StoreError::Backend(msg) => write!(f, "store backend: {msg}"),
            StoreError::ChainBroken { seq, reason } => {
                write!(f, "journal hash chain broken at seq {seq}: {reason}")
            }
            StoreError::Corrupt { seq, reason } => {
                write!(f, "journal row {seq} is corrupt: {reason}")
            }
            StoreError::ReplayDivergence { seq, reason } => {
                write!(f, "replay diverged at seq {seq}: {reason}")
            }
            StoreError::SnapshotMismatch { seq, reason } => {
                write!(
                    f,
                    "snapshot at seq {seq} does not match the journal: {reason}"
                )
            }
            StoreError::ConservationViolation(msg) => {
                write!(f, "conservation violated after replay: {msg}")
            }
            StoreError::ProjectionMismatch(msg) => {
                write!(f, "projection disagrees with the replayed ledger: {msg}")
            }
            StoreError::IdempotencyConflict(key) => {
                write!(f, "idempotency key reused with a different request: {key}")
            }
            StoreError::IllegalIntentTransition { intent, from, to } => {
                write!(f, "illegal intent transition for {intent}: {from} -> {to}")
            }
            StoreError::Poisoned => write!(
                f,
                "a journal write failed after the state changed; reopen the store"
            ),
            StoreError::Validation(msg) => write!(f, "validation error: {msg}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<CoreError> for StoreError {
    fn from(err: CoreError) -> Self {
        StoreError::Core(err)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> Self {
        StoreError::Backend(err.to_string())
    }
}
