use std::fmt;

pub const ERR_DAILY_LIMIT: &str = "ERR_DAILY_LIMIT";
pub const ERR_PER_CALL_LIMIT: &str = "ERR_PER_CALL_LIMIT";
pub const ERR_PAYEE_NOT_ALLOWED: &str = "ERR_PAYEE_NOT_ALLOWED";
pub const ERR_TOKEN_NOT_ALLOWED: &str = "ERR_TOKEN_NOT_ALLOWED";
pub const ERR_PAUSED: &str = "ERR_PAUSED";
pub const ERR_AGENT_INACTIVE: &str = "ERR_AGENT_INACTIVE";
pub const ERR_ZERO_AMOUNT: &str = "ERR_ZERO_AMOUNT";
pub const ERR_INVALID_POLICY: &str = "ERR_INVALID_POLICY";
pub const ERR_OVERFLOW: &str = "ERR_OVERFLOW";
pub const ERR_RELEASE_MISMATCH: &str = "ERR_RELEASE_MISMATCH";
pub const ERR_AGENT_OPEN_HOLDS: &str = "ERR_AGENT_OPEN_HOLDS";
pub const ERR_AGENT_DAILY_HOLDS: &str = "ERR_AGENT_DAILY_HOLDS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyError {
    DailyLimit,
    PerCallLimit,
    PayeeNotAllowed,
    TokenNotAllowed,
    Paused,
    AgentInactive,
    ZeroAmount,
    InvalidPolicy,
    Overflow,
    ReleaseMismatch,
    AgentOpenHolds,
    AgentDailyHolds,
}

impl PolicyError {
    pub const fn code(self) -> &'static str {
        match self {
            PolicyError::DailyLimit => ERR_DAILY_LIMIT,
            PolicyError::PerCallLimit => ERR_PER_CALL_LIMIT,
            PolicyError::PayeeNotAllowed => ERR_PAYEE_NOT_ALLOWED,
            PolicyError::TokenNotAllowed => ERR_TOKEN_NOT_ALLOWED,
            PolicyError::Paused => ERR_PAUSED,
            PolicyError::AgentInactive => ERR_AGENT_INACTIVE,
            PolicyError::ZeroAmount => ERR_ZERO_AMOUNT,
            PolicyError::InvalidPolicy => ERR_INVALID_POLICY,
            PolicyError::Overflow => ERR_OVERFLOW,
            PolicyError::ReleaseMismatch => ERR_RELEASE_MISMATCH,
            PolicyError::AgentOpenHolds => ERR_AGENT_OPEN_HOLDS,
            PolicyError::AgentDailyHolds => ERR_AGENT_DAILY_HOLDS,
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            PolicyError::DailyLimit => "payment would exceed the daily limit",
            PolicyError::PerCallLimit => "payment exceeds the per-call limit",
            PolicyError::PayeeNotAllowed => "receiver is not on the payee allowlist",
            PolicyError::TokenNotAllowed => "token is not on the token allowlist",
            PolicyError::Paused => "wallet is paused",
            PolicyError::AgentInactive => "agent is unknown or revoked",
            PolicyError::ZeroAmount => "amount must be greater than zero",
            PolicyError::InvalidPolicy => "policy parameters are inconsistent",
            PolicyError::Overflow => "arithmetic overflow",
            PolicyError::ReleaseMismatch => "release exceeds the reserved window total",
            PolicyError::AgentOpenHolds => "agent already has the maximum number of open holds",
            PolicyError::AgentDailyHolds => "agent has used its daily hold quota",
        }
    }
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.description())
    }
}

impl std::error::Error for PolicyError {}
