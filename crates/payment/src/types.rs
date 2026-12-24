use aps_core::Amount;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IntentId(String);

impl IntentId {
    pub fn new(id: String) -> Self {
        IntentId(id)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IntentId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(String);

impl AssetId {
    pub fn new(id: impl Into<String>) -> Self {
        AssetId(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateIntent {
    pub asset_id: AssetId,
    pub amount: Amount,
    pub expires_at_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepositIntent {
    pub intent_id: IntentId,
    pub deposit_address: String,
    pub asset_id: AssetId,
    pub amount: Amount,
    pub expires_at_unix: u64,
    pub status: IntentStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentStatus {
    Pending,
    Confirmed { tx_ref: String },
    Expired,
    Rejected { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Pending,
    Confirmed {
        tx_ref: String,
        asset_id: AssetId,
        amount: Amount,
    },
    Expired,
    Rejected {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundRequest {
    pub refund_id: String,
    pub intent_id: IntentId,
    pub amount: Amount,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    UnknownIntent(String),
    AlreadyRefunded(String),
    ProviderUnavailable,
    Validation(String),
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ProviderError::UnknownIntent(id) => write!(f, "unknown intent: {}", id),
            ProviderError::AlreadyRefunded(id) => write!(f, "intent already refunded: {}", id),
            ProviderError::ProviderUnavailable => write!(f, "provider temporarily unavailable"),
            ProviderError::Validation(msg) => write!(f, "validation error: {}", msg),
        }
    }
}

impl std::error::Error for ProviderError {}

pub trait PaymentProvider {
    fn create_intent(&mut self, req: CreateIntent) -> Result<DepositIntent, ProviderError>;

    fn observe(&mut self, intent_id: &IntentId) -> Result<Observation, ProviderError>;

    fn request_refund(
        &mut self,
        intent_id: &IntentId,
        reason: &str,
    ) -> Result<RefundRequest, ProviderError>;
}
