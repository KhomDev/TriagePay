//! Property checks for canonicalization and the verifier's input handling.

use aps_decision::{
    canonical, verify_record_bytes, Check, CheckResult, Decision, DecisionRecord, DecisionSigner,
    Execution, Issuer, JobSettlement, JobState, Lifecycle, LifecycleState, Payment,
    ReceiptEvidence, Settlement,
};
use proptest::prelude::*;

const OVERALL: [&str; 6] = [
    "schema_invalid",
    "signature_invalid",
    "signature_unverified",
    "unsigned",
    "valid_signature_consistent",
    "valid_signature_inconsistent",
];

fn record() -> DecisionRecord {
    let intent = "aps2_prop_00001";
    let receipt = ReceiptEvidence {
        transaction: "tx".to_string(),
        receipt_id: "r".to_string(),
        executor: "usdc.testnet".to_string(),
        predecessor: "agent.testnet".to_string(),
        payer: "agent.testnet".to_string(),
        receiver: "gateway.testnet".to_string(),
        amount_atomic: "1000000".to_string(),
        memo: intent.to_string(),
        block_time_unix: None,
        event_standard: "nep141".to_string(),
        event: "ft_transfer".to_string(),
    };
    let receipt_sha256 =
        canonical::digest(&serde_json::to_value(&receipt).unwrap()).expect("canonical");
    let mut record = DecisionRecord::new(
        "pd_prop".to_string(),
        1,
        "near:testnet".to_string(),
        Issuer {
            component: "triagepay-aps-api".to_string(),
            version: "0.1.0".to_string(),
        },
        Payment {
            intent_id: intent.to_string(),
            payee: "gateway.testnet".to_string(),
            asset: "usdc.testnet".to_string(),
            amount_atomic: "1000000".to_string(),
            memo: intent.to_string(),
            signer_id: "agent.testnet".to_string(),
            payer: Some("agent.testnet".to_string()),
            requirements_sha256: None,
        },
        Decision::Authorized,
        Lifecycle {
            state: LifecycleState::Settled,
            attempt: 0,
        },
    );
    record.checks = vec![
        Check {
            result: CheckResult::Passed,
            ..Check::not_evaluated("payment.receipt")
        },
        Check {
            result: CheckResult::Passed,
            ..Check::not_evaluated("ledger.deposit")
        },
    ];
    record.execution = Some(Execution {
        transaction: "tx".to_string(),
        signer_id: "agent.testnet".to_string(),
        observed: true,
        final_: true,
    });
    record.settlement = Some(Settlement {
        job: JobSettlement {
            state: JobState::Settled,
            job_id: Some("job_1".to_string()),
            report_hash: Some("ab".repeat(32)),
            deposit_idempotency_key: Some(format!("intent:{intent}")),
        },
        receipt,
        receipt_sha256,
    });
    record
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(raw in proptest::collection::vec(any::<u8>(), 0..512)) {
        let report = verify_record_bytes(&raw, &[]);
        prop_assert!(OVERALL.contains(&report.overall), "{}", report.overall);
    }

    #[test]
    fn canonical_bytes_are_stable_under_reparse(text in "[ -~]{0,256}") {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Ok(bytes) = canonical::canonical_bytes(&value) {
                let reparsed: serde_json::Value =
                    serde_json::from_slice(&bytes).expect("canonical output is JSON");
                prop_assert_eq!(
                    canonical::canonical_bytes(&reparsed).expect("reparse is canonical"),
                    bytes
                );
            }
        }
    }

    #[test]
    fn a_changed_amount_is_never_a_consistent_authorization(delta in 1u64..1_000_000) {
        let signer = DecisionSigner::from_seed([5u8; 32]);
        let mut record = record();
        record.payment.amount_atomic = (1_000_000 + u128::from(delta)).to_string();
        signer.sign_record(&mut record).expect("sign");
        let value = serde_json::to_value(&record).expect("value");
        let trusted = vec![aps_decision::TrustedKey {
            key_id: signer.key_id(),
            public_key: signer.public_key_bytes(),
        }];
        let report = aps_decision::verify_record_value(&value, None, &trusted);
        prop_assert_eq!(report.overall, "valid_signature_inconsistent");
    }
}
