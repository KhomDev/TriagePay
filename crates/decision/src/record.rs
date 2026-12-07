//! The v1 payment decision record.
//!
//! A record is an *explanation and a cryptographic commitment* to one
//! decision TriagePay made about one NEAR payment: which checks ran, what
//! each produced, the evidence behind a verified transfer, and how far the
//! payment lifecycle had advanced when the record was signed. It is never
//! an input to authorization: the API's existing checks decide, and the
//! record only describes the outcome.
//!
//! Every field is always serialized, including a `null` for an absent
//! optional value, so the canonical bytes of a record do not depend on
//! whether a caller omitted a field or wrote `null`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stable schema identifier.
pub const SCHEMA: &str = "triagepay.payment-decision";
/// Schema version implemented here.
pub const VERSION: u32 = 1;
/// Version of an individual check definition.
pub const CHECK_VERSION: u32 = 1;

/// One payment decision record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRecord {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// Always [`VERSION`].
    pub version: u32,
    /// `pd_` plus 32 lowercase hex characters.
    pub record_id: String,
    /// Unix seconds when the issuer created the record.
    pub created_at: u64,
    /// CAIP-2-style network id (`near:testnet`, `near:mainnet`, `aps:mock`).
    pub network: String,
    pub issuer: Issuer,
    pub payment: Payment,
    pub decision: Decision,
    /// Machine-readable refusal or pending reason, when there is one.
    pub reason_code: Option<String>,
    /// Every check the issuer evaluated, with its result.
    pub checks: Vec<Check>,
    /// The transaction the decision is about, once one was presented.
    pub execution: Option<Execution>,
    /// Verified transfer facts and the service-side job outcome, once the
    /// receipt was verified.
    pub settlement: Option<Settlement>,
    pub lifecycle: Lifecycle,
    /// Present only when the record was signed successfully.
    pub signature: Option<Signature>,
    /// Why there is no signature (`signing_key_unavailable`,
    /// `signing_failed`); `None` on a signed record.
    pub signature_note: Option<String>,
}

/// The component that produced the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issuer {
    /// Component name, for example `triagepay-aps-api`.
    pub component: String,
    /// Component version.
    pub version: String,
}

/// The payment the decision concerns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payment {
    /// The server-issued deposit-intent id.
    pub intent_id: String,
    /// The account the payment pays (the gateway).
    pub payee: String,
    /// The NEP-141 token contract id.
    pub asset: String,
    /// Exact amount in atomic units, a decimal string.
    pub amount_atomic: String,
    /// The binding memo the transfer had to carry. For this profile it is
    /// the intent id.
    pub memo: String,
    /// The signer id the client presented with its proof.
    pub signer_id: String,
    /// The token event's `old_owner_id`, once a receipt was verified. For
    /// a direct payment this is the payer; for a policy-wallet payment it
    /// is the wallet contract.
    pub payer: Option<String>,
    /// SHA-256 of the canonical `accepted` requirements the client echoed.
    pub requirements_sha256: Option<String>,
}

/// The decision itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// The payment was accepted and the paid call is authorized.
    Authorized,
    /// The payment was refused.
    Rejected,
    /// No final decision yet (not final on chain, or the chain could not
    /// be read).
    Pending,
}

impl Decision {
    /// The wire name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Decision::Authorized => "authorized",
            Decision::Rejected => "rejected",
            Decision::Pending => "pending",
        }
    }
}

/// Result of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    /// The check ran and passed.
    Passed,
    /// The check ran and failed.
    Failed,
    /// The check was not reached because an earlier check decided.
    NotEvaluated,
    /// The check applies but its input was not available.
    Unavailable,
}

impl CheckResult {
    /// The wire name.
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckResult::Passed => "passed",
            CheckResult::Failed => "failed",
            CheckResult::NotEvaluated => "not_evaluated",
            CheckResult::Unavailable => "unavailable",
        }
    }
}

/// One check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// Stable check identifier, for example `payment.amount_reconciliation`.
    pub id: String,
    /// Version of this check's definition.
    pub version: u32,
    pub result: CheckResult,
    /// Machine-readable reason for a failure or unavailability.
    pub reason_code: Option<String>,
    /// Which component evaluated it (`triagepay-api`, `near-chain`).
    pub source: String,
    /// Small, non-sensitive parameters relevant to the result.
    pub params: Value,
    /// Commitment to supporting evidence, when there is any.
    pub evidence: Option<EvidenceRef>,
}

impl Check {
    /// A check that has not run yet.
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

/// A commitment to evidence the issuer holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRef {
    /// `requirements`, `receipt` or `ledger_deposit`.
    pub kind: String,
    /// SHA-256 of the canonical evidence bytes, lowercase hex.
    pub sha256: String,
    /// Where the evidence came from.
    pub source: String,
}

/// The transaction a decision is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    /// The NEAR transaction hash the client presented.
    pub transaction: String,
    /// The signer id presented with it.
    pub signer_id: String,
    /// True when the issuer read the transaction from the chain.
    pub observed: bool,
    /// True when the chain reported the transaction final.
    #[serde(rename = "final")]
    pub final_: bool,
}

/// Where the payment lifecycle stood when the record was created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lifecycle {
    pub state: LifecycleState,
    /// Zero-based scan attempt that produced this record.
    pub attempt: u32,
}

/// Lifecycle states, in the order the issuer can reach them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    /// The decision was a refusal.
    Rejected,
    /// The payment is not final yet.
    Pending,
    /// The receipt was verified; the paid call did not settle.
    Verified,
    /// The receipt was verified and the paid call settled.
    Settled,
}

impl LifecycleState {
    /// The wire name.
    pub fn as_str(&self) -> &'static str {
        match self {
            LifecycleState::Rejected => "rejected",
            LifecycleState::Pending => "pending",
            LifecycleState::Verified => "verified",
            LifecycleState::Settled => "settled",
        }
    }
}

/// Verified transfer facts and the service-side outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settlement {
    pub job: JobSettlement,
    pub receipt: ReceiptEvidence,
    /// SHA-256 of the canonical `receipt` object, lowercase hex.
    pub receipt_sha256: String,
}

/// What the paid-call ledger did with the funded intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSettlement {
    pub state: JobState,
    /// The ledger job id, when a job existed.
    pub job_id: Option<String>,
    /// The report content hash a settlement was bound to.
    pub report_hash: Option<String>,
    /// The idempotency key of the deposit that funded the intent.
    pub deposit_idempotency_key: Option<String>,
}

/// Service-side job outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// The receipt verified but no job settled.
    NotSet,
    /// The job settled against a report hash.
    Settled,
    /// The job was refunded (validation or scanner failure).
    Refunded,
}

impl JobState {
    /// The wire name.
    pub fn as_str(&self) -> &'static str {
        match self {
            JobState::NotSet => "not_set",
            JobState::Settled => "settled",
            JobState::Refunded => "refunded",
        }
    }
}

/// The token receipt facts that verified the payment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptEvidence {
    /// The transaction hash.
    pub transaction: String,
    /// The token receipt id that funded the intent.
    pub receipt_id: String,
    /// Always the asset contract.
    pub executor: String,
    /// The receipt's predecessor (payer for a direct transfer, the wallet
    /// for a policy-wallet payment).
    pub predecessor: String,
    /// The NEP-141 event's `old_owner_id`.
    pub payer: String,
    /// The event's `new_owner_id` (the gateway).
    pub receiver: String,
    /// The event's amount, in atomic units.
    pub amount_atomic: String,
    /// The event's memo.
    pub memo: String,
    /// Block time of the funding receipt, unix seconds, when the node
    /// returned it.
    pub block_time_unix: Option<u64>,
    /// `nep141`.
    pub event_standard: String,
    /// `ft_transfer`.
    pub event: String,
}

/// The record's signature block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    /// `ed25519`.
    pub algorithm: String,
    /// Short identifier of the signing key: first 8 bytes of SHA-256 of
    /// the public key, lowercase hex.
    pub key_id: String,
    /// The 32-byte public key, lowercase hex.
    pub public_key: String,
    /// SHA-256 of the canonical signing payload, lowercase hex.
    pub signed_sha256: String,
    /// The 64-byte signature, lowercase hex.
    pub value: String,
}

impl DecisionRecord {
    /// A record with explicit identity values, for tests and for a caller
    /// that wants a deterministic id. Prefer [`DecisionRecord::fresh`].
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

    /// A record with a fresh id and the current time.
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

    /// The exact value a signature covers: this record with `signature`
    /// set to `null`. The verifier reconstructs it from the wire value.
    pub fn signing_value(&self) -> Value {
        let mut unsigned = self.clone();
        unsigned.signature = None;
        serde_json::to_value(unsigned).expect("a decision record is always serializable")
    }

    /// The record's canonical signing bytes.
    pub fn signing_bytes(&self) -> Result<Vec<u8>, crate::canonical::CanonicalError> {
        crate::canonical::canonical_bytes(&self.signing_value())
    }
}

/// A fresh record id: `pd_` plus 128 random bits as lowercase hex.
///
/// The operating system's random source is used. If it is unavailable the
/// id falls back to a clock-and-counter value, which is still unique
/// within a process; the record id is an identifier, not a secret.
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

/// Unix seconds.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
