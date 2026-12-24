use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA: &str = "triagepay.payment-decision";
pub const VERSION: u32 = 1;
pub const CHECK_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRecord {
    pub schema: String,
    pub version: u32,
    pub record_id: String,
    pub created_at: u64,
    pub network: String,
    pub issuer: Issuer,
    pub payment: Payment,
    pub decision: Decision,
    pub reason_code: Option<String>,
    pub checks: Vec<Check>,
    pub execution: Option<Execution>,
    pub settlement: Option<Settlement>,
    pub lifecycle: Lifecycle,
    pub signature: Option<Signature>,
    pub signature_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issuer {
    pub component: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payment {
    pub intent_id: String,
    pub payee: String,
    pub asset: String,
    pub amount_atomic: String,
    pub memo: String,
    pub signer_id: String,
    pub payer: Option<String>,
    pub requirements_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Authorized,
    Rejected,
    Pending,
}

impl Decision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Decision::Authorized => "authorized",
            Decision::Rejected => "rejected",
            Decision::Pending => "pending",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Passed,
    Failed,
    NotEvaluated,
    Unavailable,
}

impl CheckResult {
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckResult::Passed => "passed",
            CheckResult::Failed => "failed",
            CheckResult::NotEvaluated => "not_evaluated",
            CheckResult::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub id: String,
    pub version: u32,
    pub result: CheckResult,
    pub reason_code: Option<String>,
    pub source: String,
    pub params: Value,
    pub evidence: Option<EvidenceRef>,
}

impl Check {
    pub fn not_evaluated(id: &str) -> Self {
        Self {
            id: id.to_string(),
            version: CHECK_VERSION,
            result: CheckResult::NotEvaluated,
            reason_code: None,
            source: "triagepay-api".to_string(),
            params: Value::Null,
            evidence: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRef {
    pub kind: String,
    pub sha256: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub transaction: String,
    pub signer_id: String,
    pub observed: bool,
    #[serde(rename = "final")]
    pub final_: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lifecycle {
    pub state: LifecycleState,
    pub attempt: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    Rejected,
    Pending,
    Verified,
    Settled,
}

impl LifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            LifecycleState::Rejected => "rejected",
            LifecycleState::Pending => "pending",
            LifecycleState::Verified => "verified",
            LifecycleState::Settled => "settled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settlement {
    pub job: JobSettlement,
    pub receipt: ReceiptEvidence,
    pub receipt_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSettlement {
    pub state: JobState,
    pub job_id: Option<String>,
    pub report_hash: Option<String>,
    pub deposit_idempotency_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    NotSet,
    Settled,
    Refunded,
}

impl JobState {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobState::NotSet => "not_set",
            JobState::Settled => "settled",
            JobState::Refunded => "refunded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptEvidence {
    pub transaction: String,
    pub receipt_id: String,
    pub executor: String,
    pub predecessor: String,
    pub payer: String,
    pub receiver: String,
    pub amount_atomic: String,
    pub memo: String,
    pub block_time_unix: Option<u64>,
    pub event_standard: String,
    pub event: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub algorithm: String,
    pub key_id: String,
    pub public_key: String,
    pub signed_sha256: String,
    pub value: String,
}

impl DecisionRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        record_id: String,
        created_at: u64,
        network: String,
        issuer: Issuer,
        payment: Payment,
        decision: Decision,
        lifecycle: Lifecycle,
    ) -> Self {
        Self {
            schema: SCHEMA.to_string(),
            version: VERSION,
            record_id,
            created_at,
            network,
            issuer,
            payment,
            decision,
            reason_code: None,
            checks: Vec::new(),
            execution: None,
            settlement: None,
            lifecycle,
            signature: None,
            signature_note: None,
        }
    }

    pub fn fresh(
        network: impl Into<String>,
        issuer: Issuer,
        payment: Payment,
        decision: Decision,
        lifecycle: Lifecycle,
    ) -> Self {
        Self::new(
            fresh_record_id(),
            unix_now(),
            network.into(),
            issuer,
            payment,
            decision,
            lifecycle,
        )
    }

    pub fn signing_value(&self) -> Value {
        let mut unsigned = self.clone();
        unsigned.signature = None;
        serde_json::to_value(unsigned).expect("a decision record is always serializable")
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>, crate::canonical::CanonicalError> {
        crate::canonical::canonical_bytes(&self.signing_value())
    }
}

pub fn fresh_record_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::getrandom(&mut bytes).is_ok() {
        return format!("pd_{}", crate::hex::encode(&bytes));
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("pd_{:016x}{:016x}", nanos as u64, counter)
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
