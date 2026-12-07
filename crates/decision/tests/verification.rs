//! End-to-end checks for the v1 record and its verifier.

use aps_decision::{
    canonical, Check, CheckResult, Decision, DecisionRecord, DecisionSigner, EvidenceRef,
    Execution, Issuer, JobSettlement, JobState, Lifecycle, LifecycleState, Payment,
    ReceiptEvidence, Settlement, TrustedKey,
};
use serde_json::{json, Value};

const INTENT: &str = "aps2_6900c3d0_00001_9f2c61d4a7b3e05c18d2f4a6b9c7e301";

fn issuer() -> Issuer {
    Issuer {
        component: "triagepay-aps-api".to_string(),
        version: "0.1.0".to_string(),
    }
}

fn payment() -> Payment {
    Payment {
        intent_id: INTENT.to_string(),
        payee: "gateway.example.testnet".to_string(),
        asset: "usdc.example.testnet".to_string(),
        amount_atomic: "1000000".to_string(),
        memo: INTENT.to_string(),
        signer_id: "agent.example.testnet".to_string(),
        payer: Some("agent.example.testnet".to_string()),
        requirements_sha256: Some("11".repeat(32)),
    }
}

fn receipt() -> ReceiptEvidence {
    ReceiptEvidence {
        transaction: "9VrJTestTransactionHash".to_string(),
        receipt_id: "r-1".to_string(),
        executor: "usdc.example.testnet".to_string(),
        predecessor: "agent.example.testnet".to_string(),
        payer: "agent.example.testnet".to_string(),
        receiver: "gateway.example.testnet".to_string(),
        amount_atomic: "1000000".to_string(),
        memo: INTENT.to_string(),
        block_time_unix: Some(1_762_420_000),
        event_standard: "nep141".to_string(),
        event: "ft_transfer".to_string(),
    }
}

fn settlement() -> Settlement {
    let receipt = receipt();
    let digest = canonical::digest(&serde_json::to_value(&receipt).expect("receipt value"))
        .expect("canonical receipt");
    Settlement {
        job: JobSettlement {
            state: JobState::Settled,
            job_id: Some("job_0000000000000001".to_string()),
            report_hash: Some("ab".repeat(32)),
            deposit_idempotency_key: Some(format!("intent:{INTENT}")),
        },
        receipt,
        receipt_sha256: digest,
    }
}

fn passed(id: &str) -> Check {
    Check {
        result: CheckResult::Passed,
        ..Check::not_evaluated(id)
    }
}

fn authorized_record() -> DecisionRecord {
    let mut record = DecisionRecord::new(
        "pd_00000000000000000000000000000001".to_string(),
        1_765_200_000,
        "near:testnet".to_string(),
        issuer(),
        payment(),
        Decision::Authorized,
        Lifecycle {
            state: LifecycleState::Settled,
            attempt: 0,
        },
    );
    record.checks = vec![
        passed("payment.payload"),
        passed("payment.network"),
        passed("payment.intent_known"),
        passed("payment.caller_binding"),
        passed("payment.requirements"),
        passed("payment.replay"),
        passed("payment.receipt"),
        passed("payment.amount_reconciliation"),
        passed("ledger.deposit"),
        passed("service.settlement"),
    ];
    record.checks[6].evidence = Some(EvidenceRef {
        kind: "receipt".to_string(),
        sha256: settlement().receipt_sha256.clone(),
        source: "near-chain".to_string(),
    });
    record.execution = Some(Execution {
        transaction: "9VrJTestTransactionHash".to_string(),
        signer_id: "agent.example.testnet".to_string(),
        observed: true,
        final_: true,
    });
    record.settlement = Some(settlement());
    record
}

fn rejected_record() -> DecisionRecord {
    let mut record = DecisionRecord::new(
        "pd_00000000000000000000000000000002".to_string(),
        1_765_200_001,
        "near:testnet".to_string(),
        issuer(),
        payment(),
        Decision::Rejected,
        Lifecycle {
            state: LifecycleState::Rejected,
            attempt: 0,
        },
    );
    record.reason_code = Some("amount_mismatch".to_string());
    let mut failed = Check::not_evaluated("payment.amount_reconciliation");
    failed.result = CheckResult::Failed;
    failed.reason_code = Some("amount_mismatch".to_string());
    record.checks = vec![
        passed("payment.payload"),
        passed("payment.network"),
        passed("payment.intent_known"),
        passed("payment.caller_binding"),
        passed("payment.requirements"),
        passed("payment.replay"),
        passed("payment.receipt"),
        failed,
        Check::not_evaluated("ledger.deposit"),
        Check::not_evaluated("service.settlement"),
    ];
    record.execution = Some(Execution {
        transaction: "9VrJWrongAmount".to_string(),
        signer_id: "agent.example.testnet".to_string(),
        observed: true,
        final_: true,
    });
    // The transfer verified; it moved the wrong amount, so the decision is a
    // rejection while the observed receipt is still evidence.
    let mut observed = receipt();
    observed.transaction = "9VrJWrongAmount".to_string();
    observed.amount_atomic = "999999".to_string();
    let digest = canonical::digest(&serde_json::to_value(&observed).expect("receipt value"))
        .expect("canonical receipt");
    record.settlement = Some(Settlement {
        job: JobSettlement {
            state: JobState::NotSet,
            job_id: None,
            report_hash: None,
            deposit_idempotency_key: None,
        },
        receipt: observed,
        receipt_sha256: digest,
    });
    record
}

fn signed(record: &DecisionRecord) -> (DecisionSigner, Value) {
    let signer = DecisionSigner::from_seed([7u8; 32]);
    let mut record = record.clone();
    signer.sign_record(&mut record).expect("signs");
    (signer, serde_json::to_value(&record).expect("record value"))
}

fn trusted(signer: &DecisionSigner) -> Vec<TrustedKey> {
    vec![TrustedKey {
        key_id: signer.key_id(),
        public_key: signer.public_key_bytes(),
    }]
}

fn verify(value: &Value, signer: &DecisionSigner) -> aps_decision::VerificationReport {
    let bytes = serde_json::to_vec(value).expect("bytes");
    aps_decision::verify_record_bytes(&bytes, &trusted(signer))
}

#[test]
fn a_signed_authorized_record_verifies_and_explains_itself() {
    let (signer, value) = signed(&authorized_record());
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_consistent", "{report:?}");
    assert!(report.schema.ok);
    assert!(report.canonicalization.ok);
    assert!(report.canonicalization.raw_is_canonical);
    assert!(report.canonicalization.signed_digest_matches);
    assert_eq!(report.signature.state, "valid");
    assert!(report.signature.trusted_key);
    assert!(report.payment_binding.ok, "{:?}", report.payment_binding);
    assert!(report.evidence.ok, "{:?}", report.evidence);
    assert_eq!(report.settlement.claimed.as_deref(), Some("settled"));
    assert!(report.settlement.receipt_present);
    assert!(report.settlement.internally_consistent);
    assert!(!report.settlement.independently_verified);
    assert!(report
        .limitations
        .iter()
        .any(|line| line.contains("does not prove")));
}

#[test]
fn a_signed_rejected_record_verifies() {
    let (signer, value) = signed(&rejected_record());
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_consistent", "{report:?}");
    assert!(report.settlement.claimed.as_deref() == Some("rejected"));
    assert!(report.settlement.receipt_present);
    assert_eq!(report.settlement.job_state.as_deref(), Some("not_set"));
}

#[test]
fn an_amount_mismatch_must_record_a_different_observed_amount() {
    let signer = DecisionSigner::from_seed([7u8; 32]);
    let mut record = rejected_record();
    let settlement = record.settlement.as_mut().expect("observed receipt");
    settlement.receipt.amount_atomic = "1000000".to_string();
    settlement.receipt_sha256 =
        canonical::digest(&serde_json::to_value(&settlement.receipt).expect("receipt"))
            .expect("canonical");
    signer.sign_record(&mut record).expect("signs");
    let value = serde_json::to_value(&record).expect("value");
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_inconsistent");
    assert!(report
        .payment_binding
        .problems
        .iter()
        .any(|problem| problem.contains("amount_mismatch")));
}

#[test]
fn an_unknown_version_is_schema_invalid() {
    let (signer, mut value) = signed(&authorized_record());
    value["version"] = json!(2);
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "schema_invalid");
    assert!(report
        .schema
        .errors
        .iter()
        .any(|error| error.contains("version")));
}

#[test]
fn an_unsigned_record_is_reported_as_unsigned_never_verified() {
    let mut record = authorized_record();
    record.signature = None;
    record.signature_note = Some("signing_key_unavailable".to_string());
    let value = serde_json::to_value(&record).expect("record value");
    let report = aps_decision::verify_record_value(&value, None, &[]);
    assert_eq!(report.overall, "unsigned");
    assert_eq!(report.signature.state, "unsigned");
    assert_eq!(
        report.signature.reason.as_deref(),
        Some("signing_key_unavailable")
    );
}

#[test]
fn the_wrong_public_key_does_not_verify() {
    let (signer, value) = signed(&authorized_record());
    let other = DecisionSigner::from_seed([9u8; 32]);
    let bytes = serde_json::to_vec(&value).expect("bytes");
    let report = aps_decision::verify_record_bytes(&bytes, &trusted(&other));
    assert_eq!(report.overall, "signature_unverified");
    assert_eq!(report.signature.reason.as_deref(), Some("unknown_key_id"));
    let _ = signer;
}

#[test]
fn a_unknown_key_id_is_not_trusted() {
    let (_signer, mut value) = signed(&authorized_record());
    value["signature"]["key_id"] = json!("0000000000000000");
    let trusted = DecisionSigner::from_seed([7u8; 32]);
    let report = verify(&value, &trusted);
    assert_eq!(report.signature.state, "unverified");
    assert_eq!(report.signature.reason.as_deref(), Some("unknown_key_id"));
}

#[test]
fn a_forged_public_key_under_a_trusted_key_id_is_invalid() {
    let (signer, mut value) = signed(&authorized_record());
    let attacker = DecisionSigner::from_seed([3u8; 32]);
    value["signature"]["public_key"] = json!(attacker.public_key_hex());
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "signature_invalid");
    assert_eq!(
        report.signature.reason.as_deref(),
        Some("public_key_mismatch")
    );
}

#[test]
fn an_unsupported_algorithm_is_invalid() {
    let (signer, mut value) = signed(&authorized_record());
    value["signature"]["algorithm"] = json!("secp256k1");
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "signature_invalid");
    assert_eq!(
        report.signature.reason.as_deref(),
        Some("unsupported_algorithm")
    );
}

#[test]
fn malformed_input_is_schema_invalid_not_a_panic() {
    let report = aps_decision::verify_record_bytes(b"{not json", &[]);
    assert_eq!(report.overall, "schema_invalid");
    assert!(!report.schema.ok);
    assert!(!report.canonicalization.ok);
}

#[test]
fn pretty_printed_but_validly_signed_is_flagged_as_non_canonical() {
    let (signer, value) = signed(&authorized_record());
    let pretty = serde_json::to_vec_pretty(&value).expect("pretty");
    let report = aps_decision::verify_record_bytes(&pretty, &trusted(&signer));
    assert_eq!(report.overall, "valid_signature_consistent");
    assert!(!report.canonicalization.raw_is_canonical);
    assert!(report.canonicalization.signed_digest_matches);
}

#[test]
fn tampering_with_the_signed_digest_is_caught() {
    let (signer, mut value) = signed(&authorized_record());
    value["signature"]["signed_sha256"] = json!("00".repeat(32));
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "signature_invalid");
    assert_eq!(
        report.signature.reason.as_deref(),
        Some("signed_digest_mismatch")
    );
    assert!(!report.canonicalization.signed_digest_matches);
}

#[test]
fn a_signed_lie_about_the_amount_is_internally_inconsistent() {
    // The issuer holds a valid key, so the signature verifies; the record's
    // own facts still contradict each other.
    let signer = DecisionSigner::from_seed([7u8; 32]);
    let mut record = authorized_record();
    record.payment.amount_atomic = "2000000".to_string();
    signer.sign_record(&mut record).expect("signs");
    let value = serde_json::to_value(&record).expect("value");
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_inconsistent");
    assert!(!report.payment_binding.ok);
    assert!(report
        .payment_binding
        .problems
        .iter()
        .any(|problem| problem.contains("receipt.amount_atomic")));
}

#[test]
fn a_settled_claim_without_a_receipt_is_inconsistent() {
    let signer = DecisionSigner::from_seed([7u8; 32]);
    let mut record = authorized_record();
    record.settlement = None;
    signer.sign_record(&mut record).expect("signs");
    let value = serde_json::to_value(&record).expect("value");
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_inconsistent");
    assert!(report
        .payment_binding
        .problems
        .iter()
        .any(|problem| problem.contains("settled lifecycle")));
}

#[test]
fn a_passed_receipt_check_without_evidence_is_inconsistent() {
    let signer = DecisionSigner::from_seed([7u8; 32]);
    let mut record = authorized_record();
    record.lifecycle.state = LifecycleState::Verified;
    record.settlement = None;
    signer.sign_record(&mut record).expect("signs");
    let value = serde_json::to_value(&record).expect("value");
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_inconsistent");
    assert!(report
        .evidence
        .problems
        .iter()
        .any(|problem| problem.contains("payment.receipt passed without")));
}

#[test]
fn a_receipt_commitment_mismatch_is_inconsistent() {
    let signer = DecisionSigner::from_seed([7u8; 32]);
    let mut record = authorized_record();
    record
        .settlement
        .as_mut()
        .expect("settlement")
        .receipt_sha256 = "00".repeat(32);
    signer.sign_record(&mut record).expect("signs");
    let value = serde_json::to_value(&record).expect("value");
    let report = verify(&value, &signer);
    assert_eq!(report.overall, "valid_signature_inconsistent");
    assert!(report
        .evidence
        .problems
        .iter()
        .any(|problem| problem.contains("receipt_sha256")));
}

/// Mutating any signed leaf must never leave the record verifiable.
#[test]
fn every_signed_leaf_is_covered_by_the_signature() {
    let (signer, value) = signed(&authorized_record());
    let mut paths = Vec::new();
    collect_paths(&value, &mut Vec::new(), &mut paths);
    assert!(paths.len() > 20, "the record exposes leaf paths");
    for path in paths {
        if path.first().map(String::as_str) == Some("signature") {
            continue;
        }
        let mut mutated = value.clone();
        mutate_leaf(&mut mutated, &path);
        if mutated == value {
            continue;
        }
        let report = verify(&mutated, &signer);
        assert_ne!(
            report.overall, "valid_signature_consistent",
            "path {path:?} was not covered by the signature"
        );
    }
}

fn collect_paths(value: &Value, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                prefix.push(key.clone());
                collect_paths(child, prefix, out);
                prefix.pop();
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                prefix.push(index.to_string());
                collect_paths(child, prefix, out);
                prefix.pop();
            }
        }
        _ => out.push(prefix.clone()),
    }
}

fn mutate_leaf(value: &mut Value, path: &[String]) {
    let mut node = value;
    for (index, segment) in path.iter().enumerate() {
        if index + 1 == path.len() {
            match node {
                Value::Object(map) => {
                    let replacement = match map.get(segment) {
                        Some(Value::String(text)) => Value::String(format!("{text}x")),
                        Some(Value::Bool(flag)) => Value::Bool(!flag),
                        Some(Value::Number(number)) => {
                            Value::Number((number.as_i64().unwrap_or(0) + 1).into())
                        }
                        _ => Value::String("mutated".to_string()),
                    };
                    map.insert(segment.clone(), replacement);
                }
                Value::Array(items) => {
                    if let Ok(index) = segment.parse::<usize>() {
                        if let Some(item) = items.get_mut(index) {
                            *item = Value::String("mutated".to_string());
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        node = match node {
            Value::Object(map) => match map.get_mut(segment) {
                Some(child) => child,
                None => return,
            },
            Value::Array(items) => {
                match segment.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
                    Some(child) => child,
                    None => return,
                }
            }
            _ => return,
        };
    }
}
