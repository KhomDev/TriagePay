//! Offline verification of payment decision records.
//!
//! The verifier reports, separately:
//!
//! 1. whether the record is structurally valid ([`SchemaSection`]);
//! 2. whether the record is in canonical form and whether the signed
//!    digest matches ([`CanonSection`]);
//! 3. whether the signature is valid under a caller-supplied trusted key
//!    ([`SignatureSection`]);
//! 4. whether the payment bindings are internally consistent
//!    ([`BindingSection`]);
//! 5. whether evidence commitments match ([`BindingSection`]);
//! 6. what the settlement claim is and that the verifier did **not** re-read
//!    the chain ([`SettlementSection`]).
//!
//! There is deliberately no single `VALID` status. [`VerificationReport::overall`]
//! names the conjunction that was checked, and the limitations are printed
//! on every report: a valid signature proves the holder of one key signed
//! these bytes. It proves nothing about whether the issuer's checks were
//! correct, whether its inputs were true, or whether the payment settled.

use ed25519_dalek::{Signature as DalekSignature, VerifyingKey};
use serde::Serialize;
use serde_json::Value;

use crate::canonical;
use crate::hex;
use crate::record::{
    CheckResult, Decision, DecisionRecord, JobState, LifecycleState, SCHEMA, VERSION,
};
use crate::sign::{key_id_for, ALGORITHM};

/// What the verifier never establishes, printed on every report.
pub const LIMITATIONS: [&str; 3] = [
    "A valid ed25519 signature proves only that the holder of the listed public key signed this exact canonical record.",
    "It does not prove that the issuer performed its checks correctly, that its inputs were truthful, or that the record is complete.",
    "The verifier does not re-read NEAR; settlement facts are checked for internal consistency and commitment only.",
];

/// A public key the caller trusts, supplied out of band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedKey {
    /// `key_id_for(public_key)`.
    pub key_id: String,
    /// The 32-byte ed25519 public key.
    pub public_key: [u8; 32],
}

impl TrustedKey {
    /// Build a trusted key from 32 bytes of lowercase hex.
    pub fn ed25519_hex(text: &str) -> Result<Self, String> {
        let public_key = hex::decode_array::<32>(text.trim())
            .map_err(|_| "trusted public key must be 32 bytes of lowercase hex".to_string())?;
        Ok(Self {
            key_id: key_id_for(&public_key),
            public_key,
        })
    }
}

/// Schema validation result.
#[derive(Debug, Clone, Serialize)]
pub struct SchemaSection {
    pub ok: bool,
    pub errors: Vec<String>,
}

/// Canonicalization result.
#[derive(Debug, Clone, Serialize)]
pub struct CanonSection {
    pub ok: bool,
    /// True when the bytes handed to the verifier are already canonical.
    pub raw_is_canonical: bool,
    /// True when the signature block's `signed_sha256` matches the
    /// canonical signing payload.
    pub signed_digest_matches: bool,
    pub error: Option<String>,
}

/// Signature result.
#[derive(Debug, Clone, Serialize)]
pub struct SignatureSection {
    /// `valid`, `invalid`, `unverified` or `unsigned`.
    pub state: &'static str,
    pub algorithm: Option<String>,
    pub key_id: Option<String>,
    /// True when the record's key id matched a supplied trusted key.
    pub trusted_key: bool,
    pub reason: Option<String>,
}

/// Internal-consistency result (bindings or evidence).
#[derive(Debug, Clone, Serialize)]
pub struct BindingSection {
    pub ok: bool,
    pub problems: Vec<String>,
}

/// Settlement result.
#[derive(Debug, Clone, Serialize)]
pub struct SettlementSection {
    /// The record's lifecycle state.
    pub claimed: Option<String>,
    pub receipt_present: bool,
    pub job_state: Option<String>,
    /// True when the settlement facts passed the consistency checks above.
    pub internally_consistent: bool,
    /// Always false: this verifier never reads the chain.
    pub independently_verified: bool,
    pub note: &'static str,
}

/// The full structured verdict.
#[derive(Debug, Clone, Serialize)]
pub struct VerificationReport {
    /// `schema_invalid`, `signature_invalid`, `signature_unverified`,
    /// `unsigned`, `valid_signature_consistent` or
    /// `valid_signature_inconsistent`.
    pub overall: &'static str,
    pub record_id: Option<String>,
    pub schema: SchemaSection,
    pub canonicalization: CanonSection,
    pub signature: SignatureSection,
    pub payment_binding: BindingSection,
    pub evidence: BindingSection,
    pub settlement: SettlementSection,
    pub issuer_assertions: Vec<String>,
    pub limitations: Vec<&'static str>,
}

const UNSIGNED_NOTE: &str = "the record is unsigned";

/// Verify raw record bytes (UTF-8 JSON).
pub fn verify_record_bytes(raw: &[u8], trusted: &[TrustedKey]) -> VerificationReport {
    let text = match std::str::from_utf8(raw) {
        Ok(text) => text,
        Err(_) => {
            let mut report = invalid_schema("the record is not UTF-8");
            report.canonicalization.ok = false;
            return report;
        }
    };
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(err) => return invalid_schema(&format!("the record is not JSON: {err}")),
    };
    verify_record_value(&value, Some(raw), trusted)
}

/// Verify a record supplied as text.
pub fn verify_record_str(text: &str, trusted: &[TrustedKey]) -> VerificationReport {
    verify_record_bytes(text.as_bytes(), trusted)
}

/// Verify a record already parsed into a JSON value. `raw` is the exact
/// input text when it is available, so the report can state whether it was
/// canonical.
pub fn verify_record_value(
    value: &Value,
    raw: Option<&[u8]>,
    trusted: &[TrustedKey],
) -> VerificationReport {
    if !value.is_object() {
        return invalid_schema("the record must be a JSON object");
    }
    let record: DecisionRecord = match serde_json::from_value(value.clone()) {
        Ok(record) => record,
        Err(err) => {
            return invalid_schema(&format!("the record does not match the v1 schema: {err}"))
        }
    };

    let mut schema_errors = semantic_schema_errors(value, &record);
    let canonical_bytes = match canonical::canonical_bytes(value) {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            schema_errors.push(err.to_string());
            None
        }
    };
    let schema_ok = schema_errors.is_empty();

    let signing_payload = match &canonical_bytes {
        Some(_) => {
            let unsigned = record.signing_value();
            canonical::canonical_bytes(&unsigned).ok()
        }
        None => None,
    };
    let signed_digest = signing_payload.as_deref().map(canonical::sha256_hex);

    let raw_is_canonical = match (raw, &canonical_bytes) {
        (Some(raw), Some(canonical)) => raw == canonical.as_slice(),
        _ => false,
    };
    let signed_digest_matches = match (&record.signature, &signed_digest) {
        (Some(signature), Some(digest)) => signature.signed_sha256 == *digest,
        (None, _) => true,
        (Some(_), None) => false,
    };
    let canonicalization = CanonSection {
        ok: canonical_bytes.is_some() && signed_digest_matches,
        raw_is_canonical,
        signed_digest_matches,
        error: if canonical_bytes.is_none() {
            Some("the record contains a value the profile cannot canonicalize".to_string())
        } else if !signed_digest_matches {
            Some("signature.signed_sha256 does not match the canonical signing payload".to_string())
        } else {
            None
        },
    };

    let signature = verify_signature(
        &record,
        trusted,
        signing_payload.as_deref(),
        signed_digest_matches,
    );

    let payment_binding = BindingSection {
        ok: false,
        problems: binding_problems(&record),
    };
    let evidence = BindingSection {
        ok: false,
        problems: evidence_problems(&record),
    };
    let payment_binding = BindingSection {
        ok: payment_binding.problems.is_empty(),
        problems: payment_binding.problems,
    };
    let evidence = BindingSection {
        ok: evidence.problems.is_empty(),
        problems: evidence.problems,
    };

    let settlement = settlement_section(&record, payment_binding.ok && evidence.ok);

    let overall = if !schema_ok {
        "schema_invalid"
    } else {
        match signature.state {
            "invalid" => "signature_invalid",
            "unverified" => "signature_unverified",
            "unsigned" => "unsigned",
            _ if payment_binding.ok && evidence.ok => "valid_signature_consistent",
            _ => "valid_signature_inconsistent",
        }
    };

    VerificationReport {
        overall,
        record_id: Some(record.record_id.clone()),
        schema: SchemaSection {
            ok: schema_ok,
            errors: schema_errors,
        },
        canonicalization,
        signature,
        payment_binding,
        evidence,
        settlement,
        issuer_assertions: issuer_assertions(&record),
        limitations: LIMITATIONS.to_vec(),
    }
}

fn invalid_schema(message: &str) -> VerificationReport {
    VerificationReport {
        overall: "schema_invalid",
        record_id: None,
        schema: SchemaSection {
            ok: false,
            errors: vec![message.to_string()],
        },
        canonicalization: CanonSection {
            ok: false,
            raw_is_canonical: false,
            signed_digest_matches: false,
            error: None,
        },
        signature: SignatureSection {
            state: "unsigned",
            algorithm: None,
            key_id: None,
            trusted_key: false,
            reason: Some("the record could not be parsed".to_string()),
        },
        payment_binding: BindingSection {
            ok: false,
            problems: vec!["the record could not be parsed".to_string()],
        },
        evidence: BindingSection {
            ok: false,
            problems: vec!["the record could not be parsed".to_string()],
        },
        settlement: SettlementSection {
            claimed: None,
            receipt_present: false,
            job_state: None,
            internally_consistent: false,
            independently_verified: false,
            note: "not evaluated",
        },
        issuer_assertions: Vec::new(),
        limitations: LIMITATIONS.to_vec(),
    }
}

fn semantic_schema_errors(value: &Value, record: &DecisionRecord) -> Vec<String> {
    let mut errors = Vec::new();
    if record.schema != SCHEMA {
        errors.push(format!("schema must be {SCHEMA}"));
    }
    if record.version != VERSION {
        errors.push(format!("version must be {VERSION}"));
    }
    if record.record_id.trim().is_empty() {
        errors.push("record_id must be non-empty".to_string());
    }
    if record.network.trim().is_empty() {
        errors.push("network must be non-empty".to_string());
    }
    if record.issuer.component.trim().is_empty() {
        errors.push("issuer.component must be non-empty".to_string());
    }
    if record.payment.intent_id.trim().is_empty() {
        errors.push("payment.intent_id must be non-empty".to_string());
    }
    if record.payment.payee.trim().is_empty() {
        errors.push("payment.payee must be non-empty".to_string());
    }
    if record.payment.asset.trim().is_empty() {
        errors.push("payment.asset must be non-empty".to_string());
    }
    match record.payment.amount_atomic.parse::<u128>() {
        Ok(amount) if amount > 0 => {}
        _ => errors.push("payment.amount_atomic must be a positive integer string".to_string()),
    }
    let mut seen = std::collections::HashSet::new();
    for check in &record.checks {
        if check.id.trim().is_empty() {
            errors.push("a check has an empty id".to_string());
        } else if !seen.insert(check.id.as_str()) {
            errors.push(format!("check id {:?} appears more than once", check.id));
        }
    }
    if let Some(signature) = &record.signature {
        if signature.algorithm.trim().is_empty() {
            errors.push("signature.algorithm must be non-empty".to_string());
        }
        if signature.key_id.trim().is_empty() {
            errors.push("signature.key_id must be non-empty".to_string());
        }
    }
    if let Some(requirements) = &record.payment.requirements_sha256 {
        if hex::decode_array::<32>(requirements).is_err() {
            errors.push(
                "payment.requirements_sha256 must be 64 lowercase hex characters".to_string(),
            );
        }
    }
    for check in &record.checks {
        if let Some(evidence) = &check.evidence {
            if hex::decode_array::<32>(&evidence.sha256).is_err() {
                errors.push(format!(
                    "check {:?} evidence sha256 must be 64 lowercase hex characters",
                    check.id
                ));
            }
        }
    }
    // A float anywhere makes the canonical form dependent on the encoder.
    if canonical::canonical_bytes(value).is_err() {
        errors.push("the record contains a floating-point number".to_string());
    }
    errors
}

fn verify_signature(
    record: &DecisionRecord,
    trusted: &[TrustedKey],
    payload: Option<&[u8]>,
    signed_digest_matches: bool,
) -> SignatureSection {
    let Some(signature) = &record.signature else {
        return SignatureSection {
            state: "unsigned",
            algorithm: None,
            key_id: None,
            trusted_key: false,
            reason: Some(
                record
                    .signature_note
                    .clone()
                    .unwrap_or_else(|| UNSIGNED_NOTE.to_string()),
            ),
        };
    };
    let base = SignatureSection {
        state: "unverified",
        algorithm: Some(signature.algorithm.clone()),
        key_id: Some(signature.key_id.clone()),
        trusted_key: false,
        reason: None,
    };
    if signature.algorithm != ALGORITHM {
        return SignatureSection {
            state: "invalid",
            reason: Some("unsupported_algorithm".to_string()),
            ..base
        };
    }
    let Some(public_key) = hex::decode_array::<32>(&signature.public_key).ok() else {
        return SignatureSection {
            state: "invalid",
            reason: Some("malformed_public_key".to_string()),
            ..base
        };
    };
    let Some(signature_bytes) = hex::decode_array::<64>(&signature.value).ok() else {
        return SignatureSection {
            state: "invalid",
            reason: Some("malformed_signature".to_string()),
            ..base
        };
    };
    let Some(payload) = payload else {
        return SignatureSection {
            state: "invalid",
            reason: Some("unsigned_payload_unavailable".to_string()),
            ..base
        };
    };
    if trusted.is_empty() {
        return SignatureSection {
            state: "unverified",
            reason: Some("no_trusted_key_supplied".to_string()),
            ..base
        };
    }
    let Some(trusted_key) = trusted.iter().find(|key| key.key_id == signature.key_id) else {
        return SignatureSection {
            state: "unverified",
            reason: Some("unknown_key_id".to_string()),
            ..base
        };
    };
    if trusted_key.public_key != public_key {
        return SignatureSection {
            state: "invalid",
            trusted_key: true,
            reason: Some("public_key_mismatch".to_string()),
            ..base
        };
    }
    let base = SignatureSection {
        trusted_key: true,
        ..base
    };
    if !signed_digest_matches {
        return SignatureSection {
            state: "invalid",
            reason: Some("signed_digest_mismatch".to_string()),
            ..base
        };
    }
    let Ok(verifying) = VerifyingKey::from_bytes(&trusted_key.public_key) else {
        return SignatureSection {
            state: "invalid",
            reason: Some("malformed_public_key".to_string()),
            ..base
        };
    };
    let signature = DalekSignature::from_bytes(&signature_bytes);
    match verifying.verify_strict(payload, &signature) {
        Ok(()) => SignatureSection {
            state: "valid",
            ..base
        },
        Err(_) => SignatureSection {
            state: "invalid",
            reason: Some("signature_mismatch".to_string()),
            ..base
        },
    }
}

fn binding_problems(record: &DecisionRecord) -> Vec<String> {
    let mut problems = Vec::new();
    if record.payment.memo != record.payment.intent_id {
        problems.push("payment.memo is not payment.intent_id".to_string());
    }
    if let Some(execution) = &record.execution {
        if execution.transaction.trim().is_empty() {
            problems.push("execution.transaction is empty".to_string());
        }
        if execution.signer_id != record.payment.signer_id {
            problems.push("execution.signer_id differs from payment.signer_id".to_string());
        }
    }
    if record.checks.is_empty() {
        problems.push("the record carries no check results".to_string());
    }
    match record.decision {
        Decision::Authorized => {
            if record.reason_code.is_some() {
                problems.push("an authorized decision carries a reason_code".to_string());
            }
            if record.execution.is_none() {
                problems.push("an authorized decision has no execution".to_string());
            }
            if record.checks.iter().any(|check| {
                check.result == CheckResult::Failed
                    && (check.id.starts_with("payment.") || check.id.starts_with("ledger."))
            }) {
                problems.push("an authorized decision has a failed payment check".to_string());
            }
            if !matches!(
                record.lifecycle.state,
                LifecycleState::Verified | LifecycleState::Settled
            ) {
                problems.push(
                    "an authorized decision has a lifecycle state other than verified or settled"
                        .to_string(),
                );
            }
        }
        Decision::Rejected => {
            if record.lifecycle.state != LifecycleState::Rejected {
                problems.push("a rejected decision is not in the rejected lifecycle".to_string());
            }
            match &record.reason_code {
                None => problems.push("a rejected decision has no reason_code".to_string()),
                Some(reason) => {
                    let matches_failure = record.checks.iter().any(|check| {
                        check.result == CheckResult::Failed
                            && check.reason_code.as_deref() == Some(reason)
                    });
                    if !matches_failure {
                        problems.push(format!(
                            "reason_code {reason:?} is not the reason of a failed check"
                        ));
                    }
                }
            }
            if let Some(settlement) = &record.settlement {
                if settlement.job.state != JobState::NotSet {
                    problems
                        .push("a rejected decision has a job state other than not_set".to_string());
                }
            }
        }
        Decision::Pending => {
            if record.lifecycle.state != LifecycleState::Pending {
                problems.push("a pending decision is not in the pending lifecycle".to_string());
            }
            match &record.reason_code {
                None => problems.push("a pending decision has no reason_code".to_string()),
                Some(reason) => {
                    let matches_unavailable = record.checks.iter().any(|check| {
                        matches!(check.result, CheckResult::Unavailable | CheckResult::Failed)
                            && check.reason_code.as_deref() == Some(reason)
                    });
                    if !matches_unavailable {
                        problems.push(format!(
                            "reason_code {reason:?} is not the reason of an unavailable or failed check"
                        ));
                    }
                }
            }
        }
    }
    match record.lifecycle.state {
        LifecycleState::Settled => {
            if record.settlement.is_none() {
                problems.push("a settled lifecycle has no settlement evidence".to_string());
            }
            if !record.checks.iter().any(|check| {
                check.id == "service.settlement" && check.result == CheckResult::Passed
            }) {
                problems
                    .push("a settled lifecycle has no passed service.settlement check".to_string());
            }
        }
        LifecycleState::Verified => {
            if record.settlement.is_none() {
                problems.push("a verified lifecycle has no settlement evidence".to_string());
            }
            if record.checks.iter().any(|check| {
                check.id == "service.settlement" && check.result == CheckResult::Passed
            }) {
                problems
                    .push("a verified lifecycle has a passed service.settlement check".to_string());
            }
        }
        LifecycleState::Rejected | LifecycleState::Pending => {}
    }
    if let Some(settlement) = &record.settlement {
        let receipt = &settlement.receipt;
        if record.execution.is_none() {
            problems.push("settlement evidence exists without an execution".to_string());
        } else if let Some(execution) = &record.execution {
            if receipt.transaction != execution.transaction {
                problems.push("receipt.transaction differs from execution.transaction".to_string());
            }
        }
        if receipt.executor != record.payment.asset {
            problems.push("receipt.executor is not payment.asset".to_string());
        }
        if receipt.receiver != record.payment.payee {
            problems.push("receipt.receiver is not payment.payee".to_string());
        }
        let amount_mismatch = record.decision == Decision::Rejected
            && record.reason_code.as_deref() == Some("amount_mismatch");
        if amount_mismatch {
            if receipt.amount_atomic == record.payment.amount_atomic {
                problems.push(
                    "an amount_mismatch decision records the required amount as observed"
                        .to_string(),
                );
            }
        } else if receipt.amount_atomic != record.payment.amount_atomic {
            problems.push("receipt.amount_atomic is not payment.amount_atomic".to_string());
        }
        if receipt.memo != record.payment.memo {
            problems.push("receipt.memo is not payment.memo".to_string());
        }
        if let Some(payer) = &record.payment.payer {
            if &receipt.payer != payer {
                problems.push("receipt.payer is not payment.payer".to_string());
            }
        }
        if receipt.amount_atomic.parse::<u128>().is_err() {
            problems.push("receipt.amount_atomic is not an integer".to_string());
        }
        match settlement.job.state {
            JobState::Settled => {
                if settlement.job.job_id.as_deref().unwrap_or("").is_empty() {
                    problems.push("a settled job has no job_id".to_string());
                }
                match settlement.job.report_hash.as_deref() {
                    Some(hash) if hex::decode_array::<32>(hash).is_ok() => {}
                    _ => problems.push("a settled job has no 64-hex report_hash".to_string()),
                }
                if record.lifecycle.state != LifecycleState::Settled {
                    problems.push("a settled job has a lifecycle other than settled".to_string());
                }
            }
            JobState::NotSet | JobState::Refunded => {
                if record.lifecycle.state == LifecycleState::Settled {
                    problems.push("a settled lifecycle has a job that did not settle".to_string());
                }
            }
        }
    }
    problems
}

fn evidence_problems(record: &DecisionRecord) -> Vec<String> {
    let mut problems = Vec::new();
    let receipt_check = record
        .checks
        .iter()
        .find(|check| check.id == "payment.receipt");
    if receipt_check.is_some_and(|check| check.result == CheckResult::Passed)
        && record.settlement.is_none()
    {
        problems.push("payment.receipt passed without settlement evidence".to_string());
    }
    let deposit_check = record
        .checks
        .iter()
        .find(|check| check.id == "ledger.deposit");
    if deposit_check.is_some_and(|check| check.result == CheckResult::Passed) {
        match record.settlement.as_ref() {
            Some(settlement) => {
                let expected = format!("intent:{}", record.payment.intent_id);
                if settlement.job.deposit_idempotency_key.as_deref() != Some(expected.as_str()) {
                    problems.push(
                        "ledger.deposit passed without the intent:<id> deposit key".to_string(),
                    );
                }
            }
            None => problems.push("ledger.deposit passed without settlement evidence".to_string()),
        }
    }
    if let Some(settlement) = &record.settlement {
        let receipt = serde_json::to_value(&settlement.receipt).unwrap_or(Value::Null);
        match canonical::digest(&receipt) {
            Ok(digest) if digest == settlement.receipt_sha256 => {}
            Ok(_) => {
                problems.push("settlement.receipt_sha256 does not match the receipt".to_string())
            }
            Err(_) => problems.push("settlement.receipt cannot be canonicalized".to_string()),
        }
        if settlement.receipt.event_standard != "nep141" {
            problems.push("settlement.receipt is not a nep141 event".to_string());
        }
        if settlement.receipt.event != "ft_transfer" {
            problems.push("settlement.receipt is not an ft_transfer".to_string());
        }
    }
    problems
}

fn settlement_section(record: &DecisionRecord, consistent: bool) -> SettlementSection {
    SettlementSection {
        claimed: Some(record.lifecycle.state.as_str().to_string()),
        receipt_present: record.settlement.is_some(),
        job_state: record
            .settlement
            .as_ref()
            .map(|settlement| settlement.job.state.as_str().to_string()),
        internally_consistent: consistent,
        independently_verified: false,
        note: "the verifier does not read NEAR; the receipt facts are the issuer's record of a chain read",
    }
}

fn issuer_assertions(record: &DecisionRecord) -> Vec<String> {
    let mut assertions = vec![
        "the decision and every check result are the issuer's own claims".to_string(),
        "payment.signer_id was supplied by the client; payment.payer is the issuer's reading of the token event".to_string(),
    ];
    if record.settlement.is_some() {
        assertions.push(
            "the settlement receipt is the issuer's record of a verified transaction; this verifier does not re-read it"
                .to_string(),
        );
    }
    if record.signature.is_some() {
        assertions.push(
            "the signature authenticates the record's bytes, not the truth of its claims"
                .to_string(),
        );
    }
    assertions
}

/// The check ids the v1 TriagePay x402 profile can emit, in evaluation
/// order. A verifier may use this list to recognise an incomplete record;
/// it does not require every id to be present.
pub const CHECK_IDS: [&str; 10] = [
    "payment.payload",
    "payment.network",
    "payment.intent_known",
    "payment.caller_binding",
    "payment.requirements",
    "payment.replay",
    "payment.receipt",
    "payment.amount_reconciliation",
    "ledger.deposit",
    "service.settlement",
];
