//! Print the three fictional records used as examples in
//! `docs/protocols/payment-decision-record.md`.
//!
//! Run from the repository root:
//!
//! ```text
//! cargo run -p aps-decision --example decision_examples
//! ```
//!
//! The signing seed below is a throwaway test key. It is published with the
//! examples on purpose (so the verifier output in the document can be
//! reproduced) and must never be used for anything else.

use aps_decision::{
    canonical, Check, CheckResult, Decision, DecisionRecord, DecisionSigner, EvidenceRef,
    Execution, Issuer, JobSettlement, JobState, Lifecycle, LifecycleState, Payment,
    ReceiptEvidence, Settlement,
};
use serde_json::json;

const INTENT: &str = "aps2_6900c3d0_00001_9f2c61d4a7b3e05c18d2f4a6b9c7e301";
const TX: &str = "9VrJExampleTransactionHash11111111111111111111";
const EXAMPLE_SEED: [u8; 32] = [42u8; 32];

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
        requirements_sha256: Some(canonical::sha256_hex(b"example requirements")),
    }
}

fn passed(id: &str) -> Check {
    Check {
        result: CheckResult::Passed,
        ..Check::not_evaluated(id)
    }
}

fn receipt(amount: &str) -> ReceiptEvidence {
    ReceiptEvidence {
        transaction: TX.to_string(),
        receipt_id: "H9x2ExampleReceipt1111111111111111111".to_string(),
        executor: "usdc.example.testnet".to_string(),
        predecessor: "agent.example.testnet".to_string(),
        payer: "agent.example.testnet".to_string(),
        receiver: "gateway.example.testnet".to_string(),
        amount_atomic: amount.to_string(),
        memo: INTENT.to_string(),
        block_time_unix: Some(1_765_200_000),
        event_standard: "nep141".to_string(),
        event: "ft_transfer".to_string(),
    }
}

fn settlement(receipt: ReceiptEvidence, job: JobSettlement) -> Settlement {
    let digest = canonical::digest(&serde_json::to_value(&receipt).expect("receipt"))
        .expect("canonical receipt");
    Settlement {
        job,
        receipt,
        receipt_sha256: digest,
    }
}

fn base(id: &str, decision: Decision, state: LifecycleState) -> DecisionRecord {
    DecisionRecord::new(
        id.to_string(),
        1_765_200_100,
        "near:testnet".to_string(),
        issuer(),
        payment(),
        decision,
        Lifecycle { state, attempt: 0 },
    )
}

fn execution() -> Execution {
    Execution {
        transaction: TX.to_string(),
        signer_id: "agent.example.testnet".to_string(),
        observed: true,
        final_: true,
    }
}

fn authorized_verified() -> DecisionRecord {
    // The receipt verified and funded the intent; the paid scan failed
    // validation, so the job was refunded and the payment was retained.
    let mut record = base(
        "pd_example_authorized",
        Decision::Authorized,
        LifecycleState::Verified,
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
        Check {
            result: CheckResult::Failed,
            reason_code: Some("envelope_invalid".to_string()),
            ..Check::not_evaluated("service.settlement")
        },
    ];
    record.execution = Some(execution());
    let mut receipt = receipt("1000000");
    receipt.block_time_unix = Some(1_765_200_010);
    let settlement = settlement(
        receipt,
        JobSettlement {
            state: JobState::Refunded,
            job_id: Some("job_0000000000000001".to_string()),
            report_hash: None,
            deposit_idempotency_key: Some(format!("intent:{INTENT}")),
        },
    );
    record.checks[6].evidence = Some(EvidenceRef {
        kind: "receipt".to_string(),
        sha256: settlement.receipt_sha256.clone(),
        source: "near-chain".to_string(),
    });
    record.settlement = Some(settlement);
    record
}

fn rejected() -> DecisionRecord {
    let mut record = base(
        "pd_example_rejected",
        Decision::Rejected,
        LifecycleState::Rejected,
    );
    record.reason_code = Some("amount_mismatch".to_string());
    record.checks = vec![
        passed("payment.payload"),
        passed("payment.network"),
        passed("payment.intent_known"),
        passed("payment.caller_binding"),
        passed("payment.requirements"),
        passed("payment.replay"),
        passed("payment.receipt"),
        Check {
            result: CheckResult::Failed,
            reason_code: Some("amount_mismatch".to_string()),
            ..Check::not_evaluated("payment.amount_reconciliation")
        },
        Check::not_evaluated("ledger.deposit"),
        Check::not_evaluated("service.settlement"),
    ];
    record.execution = Some(execution());
    let settlement = settlement(
        receipt("999999"),
        JobSettlement {
            state: JobState::NotSet,
            job_id: None,
            report_hash: None,
            deposit_idempotency_key: None,
        },
    );
    record.checks[6].evidence = Some(EvidenceRef {
        kind: "receipt".to_string(),
        sha256: settlement.receipt_sha256.clone(),
        source: "near-chain".to_string(),
    });
    record.settlement = Some(settlement);
    record
}

fn authorized_settled() -> DecisionRecord {
    let mut record = base(
        "pd_example_settled",
        Decision::Authorized,
        LifecycleState::Settled,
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
    record.execution = Some(execution());
    let settlement = settlement(
        receipt("1000000"),
        JobSettlement {
            state: JobState::Settled,
            job_id: Some("job_0000000000000002".to_string()),
            report_hash: Some(canonical::sha256_hex(b"example report")),
            deposit_idempotency_key: Some(format!("intent:{INTENT}")),
        },
    );
    record.checks[6].evidence = Some(EvidenceRef {
        kind: "receipt".to_string(),
        sha256: settlement.receipt_sha256.clone(),
        source: "near-chain".to_string(),
    });
    record.settlement = Some(settlement);
    record
}

fn main() {
    let signer = DecisionSigner::from_seed(EXAMPLE_SEED);
    let mut records = vec![authorized_verified(), rejected(), authorized_settled()];
    for record in &mut records {
        signer.sign_record(record).expect("sign example record");
    }
    println!(
        "{}",
        json!({
            "algorithm": "ed25519",
            "public_key_hex": signer.public_key_hex(),
            "key_id": signer.key_id(),
        })
    );
    for record in &records {
        println!(
            "{}",
            serde_json::to_string_pretty(record).expect("record JSON")
        );
    }
}
