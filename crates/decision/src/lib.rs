//! TriagePay payment decision records.
//!
//! A decision record explains one payment decision: which checks the
//! gateway ran, what each produced, the verified transfer evidence behind an
//! authorization, and how far the payment lifecycle had advanced when the
//! record was signed. It is an auditability feature, not an authorization
//! input: `crates/api` decides exactly as before, and a signing failure never
//! changes a payment outcome.
//!
//! A record is signed with ed25519 over its canonical JSON ([`canonical`]).
//! [`verify`] reports schema, canonicalization, signature, payment binding,
//! evidence and settlement separately, and never returns a bare "valid".
//!
//! This is a TriagePay-native NEAR payment profile. It is not the upstream
//! x402 standard, and nothing here is independently audited.

pub mod canonical;
pub mod hex;
pub mod record;
pub mod sign;
pub mod verify;

pub use record::{
    Check, CheckResult, Decision, DecisionRecord, EvidenceRef, Execution, Issuer, JobSettlement,
    JobState, Lifecycle, LifecycleState, Payment, ReceiptEvidence, Settlement, Signature,
    CHECK_VERSION, SCHEMA, VERSION,
};
pub use sign::{DecisionSigner, SignerError, ALGORITHM, ENV_SIGNING_KEY};
pub use verify::{
    verify_record_bytes, verify_record_str, verify_record_value, BindingSection, CanonSection,
    SchemaSection, SettlementSection, SignatureSection, TrustedKey, VerificationReport, CHECK_IDS,
    LIMITATIONS,
};
