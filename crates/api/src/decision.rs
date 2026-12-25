use std::collections::HashMap;
use std::sync::RwLock;

use aps_decision::{
    canonical, Check, CheckResult, Decision, DecisionRecord, DecisionSigner, EvidenceRef,
    Execution, Issuer, JobSettlement, Lifecycle, LifecycleState, Payment, ReceiptEvidence,
    Settlement, CHECK_IDS,
};
use aps_near::TransferEvidence;
use serde_json::Value;

use crate::AppState;

pub const ISSUER_COMPONENT: &str = "triagepay-aps-api";

pub(crate) struct DecisionRecorder {
    signer: Option<DecisionSigner>,
    records: RwLock<HashMap<String, Value>>,
}

impl DecisionRecorder {
    pub(crate) fn new(signer: Option<DecisionSigner>) -> Self {
        Self {
            signer,
            records: RwLock::new(HashMap::new()),
        }
    }

    pub(crate) fn signer(&self) -> Option<&DecisionSigner> {
        self.signer.as_ref()
    }

    pub(crate) fn put(&self, intent_id: &str, record: Value) {
        if let Ok(mut records) = self.records.write() {
            records.insert(intent_id.to_string(), record);
        }
    }

    pub(crate) fn get(&self, intent_id: &str) -> Option<Value> {
        self.records
            .read()
            .ok()
            .and_then(|records| records.get(intent_id).cloned())
    }

    pub(crate) fn forget(&self, intent_ids: &[aps_payment::IntentId]) {
        if let Ok(mut records) = self.records.write() {
            for id in intent_ids {
                records.remove(id.as_str());
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DecisionFacts {
    pub network: String,
    pub intent_id: String,
    pub payee: String,
    pub asset: String,
    pub amount_atomic: String,
    pub memo: String,
    pub signer_id: String,
    pub payer: Option<String>,
    pub requirements_sha256: Option<String>,
    pub transaction: String,
    pub attempt: u32,
}

impl DecisionFacts {
    fn payment(&self) -> Payment {
        Payment {
            intent_id: self.intent_id.clone(),
            payee: self.payee.clone(),
            asset: self.asset.clone(),
            amount_atomic: self.amount_atomic.clone(),
            memo: self.memo.clone(),
            signer_id: self.signer_id.clone(),
            payer: self.payer.clone(),
            requirements_sha256: self.requirements_sha256.clone(),
        }
    }

    fn execution(&self, observed: bool, final_: bool) -> Execution {
        Execution {
            transaction: self.transaction.clone(),
            signer_id: self.signer_id.clone(),
            observed,
            final_,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CheckPlan {
    checks: Vec<Check>,
}

impl CheckPlan {
    pub(crate) fn x402() -> Self {
        Self {
            checks: CHECK_IDS
                .iter()
                .map(|id| Check::not_evaluated(id))
                .collect(),
        }
    }

    pub(crate) fn pass(&mut self, id: &str) {
        self.set(id, CheckResult::Passed, None, Value::Null);
    }

    pub(crate) fn pass_with(&mut self, id: &str, params: Value) {
        self.set(id, CheckResult::Passed, None, params);
    }

    pub(crate) fn fail(&mut self, id: &str, reason: &str) {
        self.set(id, CheckResult::Failed, Some(reason), Value::Null);
    }

    pub(crate) fn unavailable(&mut self, id: &str, reason: &str) {
        self.set(id, CheckResult::Unavailable, Some(reason), Value::Null);
    }

    pub(crate) fn attach_receipt_evidence(&mut self, sha256: &str) {
        if let Some(check) = self.checks.iter_mut().find(|c| c.id == "payment.receipt") {
            check.evidence = Some(EvidenceRef {
                kind: "receipt".to_string(),
                sha256: sha256.to_string(),
                source: "near-chain".to_string(),
            });
        }
    }

    fn set(&mut self, id: &str, result: CheckResult, reason: Option<&str>, params: Value) {
        if let Some(check) = self.checks.iter_mut().find(|check| check.id == id) {
            check.result = result;
            check.reason_code = reason.map(str::to_string);
            check.params = params;
        }
    }

    pub(crate) fn finish(self) -> Vec<Check> {
        self.checks
    }
}

pub(crate) fn requirements_digest(accepted: &Value) -> Option<String> {
    canonical::digest(accepted).ok()
}

pub(crate) fn settlement_evidence(evidence: &TransferEvidence, job: JobSettlement) -> Settlement {
    let receipt = ReceiptEvidence {
        transaction: evidence.tx_hash.clone(),
        receipt_id: evidence.receipt_id.clone(),
        executor: evidence.executor_id.clone(),
        predecessor: evidence.predecessor_id.clone(),
        payer: evidence.payer_id.clone(),
        receiver: evidence.receiver_id.clone(),
        amount_atomic: evidence.amount_atomic.clone(),
        memo: evidence.memo.clone(),
        block_time_unix: evidence.block_time_unix,
        event_standard: "nep141".to_string(),
        event: "ft_transfer".to_string(),
    };
    let receipt_sha256 = canonical::digest(
        &serde_json::to_value(&receipt).expect("a receipt evidence object is serializable"),
    )
    .unwrap_or_default();
    Settlement {
        job,
        receipt,
        receipt_sha256,
    }
}

fn issuer() -> Issuer {
    Issuer {
        component: ISSUER_COMPONENT.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn record_rejected(
    state: &AppState,
    facts: &DecisionFacts,
    checks: CheckPlan,
    reason: &str,
    observed: bool,
    final_: bool,
    settlement: Option<Settlement>,
) -> Value {
    let mut record = DecisionRecord::fresh(
        facts.network.clone(),
        issuer(),
        facts.payment(),
        Decision::Rejected,
        Lifecycle {
            state: LifecycleState::Rejected,
            attempt: facts.attempt,
        },
    );
    record.reason_code = Some(reason.to_string());
    record.checks = checks.finish();
    record.execution = Some(facts.execution(observed, final_));
    record.settlement = settlement;
    finish(state, facts, record)
}

pub(crate) fn record_pending(
    state: &AppState,
    facts: &DecisionFacts,
    checks: CheckPlan,
    reason: &str,
    observed: bool,
) -> Value {
    let mut record = DecisionRecord::fresh(
        facts.network.clone(),
        issuer(),
        facts.payment(),
        Decision::Pending,
        Lifecycle {
            state: LifecycleState::Pending,
            attempt: facts.attempt,
        },
    );
    record.reason_code = Some(reason.to_string());
    record.checks = checks.finish();
    record.execution = Some(facts.execution(observed, false));
    finish(state, facts, record)
}

pub(crate) fn record_authorized(
    state: &AppState,
    facts: &DecisionFacts,
    checks: CheckPlan,
    settlement: Settlement,
    lifecycle: LifecycleState,
) -> Value {
    let mut record = DecisionRecord::fresh(
        facts.network.clone(),
        issuer(),
        facts.payment(),
        Decision::Authorized,
        Lifecycle {
            state: lifecycle,
            attempt: facts.attempt,
        },
    );
    record.checks = checks.finish();
    record.execution = Some(facts.execution(true, true));
    record.settlement = Some(settlement);
    finish(state, facts, record)
}

fn finish(state: &AppState, facts: &DecisionFacts, mut record: DecisionRecord) -> Value {
    let recorder = state.decision_recorder();
    match recorder.signer() {
        Some(signer) => {
            if signer.sign_record(&mut record).is_err() {
                record.signature = None;
                record.signature_note = Some("signing_failed".to_string());
            }
        }
        None => {
            record.signature = None;
            record.signature_note = Some("signing_key_unavailable".to_string());
        }
    }
    let value = serde_json::to_value(&record).unwrap_or(Value::Null);
    recorder.put(&facts.intent_id, value.clone());
    value
}
