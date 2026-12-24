use crate::money::Amount;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    Overflow,
    InsufficientFunds {
        account: String,
        needed: Amount,
        available: Amount,
    },
    UnknownAccount(String),
    IdempotencyConflict(String),
    UnknownJob(String),
    IllegalTransition {
        job: String,
        from: String,
        to: String,
    },
    Validation(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            CoreError::Overflow => write!(f, "arithmetic overflow in atomic units"),
            CoreError::InsufficientFunds {
                account,
                needed,
                available,
            } => {
                let d = crate::money::SETTLEMENT_DECIMALS;
                write!(
                    f,
                    "insufficient funds for account {}: needed {}, available {}",
                    account,
                    needed.format(d),
                    available.format(d)
                )
            }
            CoreError::UnknownAccount(a) => write!(f, "unknown account: {}", a),
            CoreError::IdempotencyConflict(k) => {
                write!(f, "idempotency key reused with a different payload: {}", k)
            }
            CoreError::UnknownJob(j) => write!(f, "unknown job: {}", j),
            CoreError::IllegalTransition { job, from, to } => {
                write!(f, "illegal transition for job {}: {} -> {}", job, from, to)
            }
            CoreError::Validation(msg) => write!(f, "validation error: {}", msg),
        }
    }
}

impl std::error::Error for CoreError {}
