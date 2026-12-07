//! x402 v2 transport over the deposit-intent ledger, plus facilitator
//! endpoints for the NEAR client-submitted payment-proof method.
//!
//! Pinned specification: x402 v2 (`specs/x402-specification-v2.md` at
//! x402-foundation/x402 commit e187dda1ef, `specs/transports-v2/http.md`
//! at the same commit, the `exact` scheme families in
//! `specs/schemes/exact/scheme_exact.md` at 8228bd6d83, and the NEAR
//! binding `scheme_exact_near.md` at f5dd40efb4). See
//! docs/protocols/x402-near.md for the profile this module implements.
//!
//! Headers (base64-encoded JSON, exactly as the HTTP transport names
//! them): `PAYMENT-REQUIRED` (server to client, with 402),
//! `PAYMENT-SIGNATURE` (client to server, a full v2 `PaymentPayload`),
//! `PAYMENT-RESPONSE` (server to client, a `SettlementResponse`).
//!
//! Method: scheme `exact`, `extra.assetTransferMethod = "near-tx-proof"`,
//! `extra.paymentFlow = "upfront"` (the client-submitted family MUST use
//! upfront). The flow:
//!
//! 1. `POST /v2/scan` without a payment header creates a fresh deposit
//!    intent and answers 402 with requirements whose `extra.memo` is the
//!    intent id: a server-issued, single-use nonce the payment carries.
//! 2. The client pays: a direct `ft_transfer`, or a policy-wallet `pay`,
//!    to `payTo` with that memo.
//! 3. The client retries with `PAYMENT-SIGNATURE`, whose `payload` is
//!    `{network, intent_id, tx_hash, signer_id}`.
//! 4. The server verifies the receipt tree (aps_near::verify), funds the
//!    intent through the same idempotent path as the payment-intent
//!    routes, reserves, scans, settles, and answers 200 with
//!    `PAYMENT-RESPONSE`.
//!
//! There is no second funding path: the deposit uses the idempotency key
//! `intent:<id>` shared with `POST /payment/intents/{id}/observations`,
//! and reconciliation is the pure `aps_payment::reconcile`.

// Handlers in this module return a finished HTTP response on both paths
// (a payment failure carries headers, not just an error body), so the
// error type is axum's Response. It is built once per request; boxing it
// would buy nothing.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use aps_core::{Amount, ReportHash};
use aps_decision::{JobSettlement, JobState, LifecycleState};
use aps_payment::{
    AssetId, CreateIntent, DepositIntent, IntentId, ProviderError, ReconcileOutcome,
};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::decision::{self, CheckPlan, DecisionFacts};
use crate::dto::{AmountJson, SettlementJson};
use crate::error::ApiError;
use crate::payment::{observe_and_fund, FundingResult};
use crate::scanbridge::ScanOutcome;
use crate::AppState;

/// The protocol version this module speaks.
pub const X402_VERSION: u64 = 2;
/// Server to client, with 402: base64 JSON `PaymentRequired`.
pub const HEADER_PAYMENT_REQUIRED: &str = "payment-required";
/// Client to server: base64 JSON `PaymentPayload`.
pub const HEADER_PAYMENT_SIGNATURE: &str = "payment-signature";
/// Server to client: base64 JSON `SettlementResponse`.
pub const HEADER_PAYMENT_RESPONSE: &str = "payment-response";
/// The scheme: `exact`.
pub const SCHEME: &str = "exact";
/// The proposed NEAR client-submitted method (not upstream).
pub const TRANSFER_METHOD: &str = "near-tx-proof";
/// Client-submitted methods MUST use the upfront flow.
pub const PAYMENT_FLOW: &str = "upfront";
/// The paid resource.
pub const RESOURCE_PATH: &str = "/v2/scan";
/// Default validity window of a requirement (and its deposit intent).
pub const DEFAULT_MAX_TIMEOUT_SECS: u64 = 900;

/// How many scans one funded proof may start. Each failed scan can cost a
/// billed model call, so retries with the same proof are bounded; after
/// the limit the payment is kept for an operator refund.
pub const MAX_SCAN_ATTEMPTS: u32 = 3;
/// Seconds a client should wait before retrying a pending settlement.
pub const RETRY_AFTER_SECS: u64 = 3;
/// Least seconds between two sweeps of expired, unpaid requirements.
pub const PRUNE_INTERVAL_SECS: u64 = 30;

/// Static x402 configuration of this server.
#[derive(Debug, Clone)]
pub struct X402Config {
    /// CAIP-2-style network id: `near:mainnet`, `near:testnet` or the
    /// development-only `aps:mock`.
    pub network: String,
    /// The settlement asset (NEP-141 contract id for NEAR).
    pub asset: String,
    /// Price of one `scan.v1` call, in atomic units of the asset.
    pub price: Amount,
    /// Validity window of a requirement, in seconds.
    pub max_timeout_secs: u64,
    /// Least seconds between two sweeps of expired, unpaid requirements.
    pub prune_interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Proof {
    tx_hash: String,
    signer_id: String,
}

#[derive(Debug, Clone)]
struct Settled {
    request: Value,
    body: Value,
    payment_response: Value,
}

#[derive(Debug, Clone)]
struct IntentRecord {
    caller: String,
    account: String,
    amount: Amount,
    pay_to: String,
    /// When the requirement stops being payable.
    expires_at_unix: u64,
    /// The proof that funded this intent, once claimed.
    proof: Option<Proof>,
    /// Scan attempts that ended without a settlement (refunded jobs).
    attempts: u32,
    settled: Option<Settled>,
}

#[derive(Debug, Default)]
struct Book {
    intents: HashMap<String, IntentRecord>,
    /// Consumption keys (`<network>:<tx_hash>`) to their owner tag.
    consumed: HashMap<String, String>,
}

/// Process-local x402 state: issued requirements, claimed proofs, and
/// per-intent serialization locks.
#[derive(Debug)]
pub struct X402State {
    config: X402Config,
    book: Mutex<Book>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Unix time of the last sweep of expired, unpaid requirements.
    last_prune: Mutex<u64>,
}

impl X402State {
    /// Build the state for a configuration.
    pub fn new(config: X402Config) -> Self {
        Self {
            config,
            book: Mutex::new(Book::default()),
            locks: Mutex::new(HashMap::new()),
            last_prune: Mutex::new(0),
        }
    }

    /// The configuration in use.
    pub fn config(&self) -> &X402Config {
        &self.config
    }

    fn book(&self) -> Result<std::sync::MutexGuard<'_, Book>, Response> {
        self.book
            .lock()
            .map_err(|_| ApiError::internal("x402 state is unavailable").into_response())
    }

    fn lock_for(&self, intent_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        match self.locks.lock() {
            Ok(mut locks) => Arc::clone(locks.entry(intent_id.to_string()).or_default()),
            Err(_) => Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Whether a requirement with this id was issued and is still held.
    fn knows(&self, intent_id: &str) -> bool {
        self.book
            .lock()
            .map(|book| book.intents.contains_key(intent_id))
            .unwrap_or(false)
    }

    /// True at most once per `prune_interval_secs`.
    fn prune_due(&self, now: u64) -> bool {
        match self.last_prune.lock() {
            Ok(mut last) if now >= last.saturating_add(self.config.prune_interval_secs) => {
                *last = now;
                true
            }
            _ => false,
        }
    }

    /// Requirements that expired without a claimed proof.
    fn expired_unpaid(&self, now: u64) -> Vec<String> {
        self.book
            .lock()
            .map(|book| {
                book.intents
                    .iter()
                    .filter(|(_, record)| record.proof.is_none() && now >= record.expires_at_unix)
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Drop the records and locks of forgotten requirements.
    fn forget(&self, intent_ids: &[IntentId]) {
        if let Ok(mut book) = self.book.lock() {
            for id in intent_ids {
                book.intents.remove(id.as_str());
            }
        }
        if let Ok(mut locks) = self.locks.lock() {
            for id in intent_ids {
                locks.remove(id.as_str());
            }
        }
    }
}

/// Sweep requirements that expired without anyone trying to pay them, so
/// that unpaid requests hold memory for one validity window at most. The
/// provider decides what may go: an intent someone presented a
/// transaction for is kept for the operator.
async fn prune_expired(state: &AppState, now: u64) {
    let x402 = state.x402();
    if !x402.prune_due(now) {
        return;
    }
    let candidates: Vec<IntentId> = x402
        .expired_unpaid(now)
        .into_iter()
        .map(IntentId::new)
        .collect();
    if candidates.is_empty() {
        return;
    }
    let forgotten = {
        let mut provider = state.payment().lock().await;
        provider.sync_clock(now);
        provider.forget_unpaid(&candidates)
    };
    x402.forget(&forgotten);
    state.forget_intents(&forgotten);
    state.decision_recorder().forget(&forgotten);
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Base64 (standard alphabet, padded) of a JSON value.
pub fn encode_header(value: &Value) -> String {
    base64::engine::general_purpose::STANDARD.encode(value.to_string().as_bytes())
}

/// Decode a base64 JSON header; accepts the standard and URL-safe
/// alphabets, padded or not.
pub fn decode_header(raw: &str) -> Result<Value, String> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    let raw = raw.trim();
    let bytes = STANDARD
        .decode(raw)
        .or_else(|_| STANDARD_NO_PAD.decode(raw))
        .or_else(|_| URL_SAFE.decode(raw))
        .or_else(|_| URL_SAFE_NO_PAD.decode(raw))
        .map_err(|_| "the header is not valid base64".to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| "the header does not decode to JSON".to_string())
}

fn header_value(value: &Value) -> HeaderValue {
    // Base64 output is always a valid header value.
    HeaderValue::from_str(&encode_header(value)).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// A `SettlementResponse` (core spec 5.3).
fn settlement_response(
    success: bool,
    error_reason: Option<&str>,
    transaction: &str,
    network: &str,
    payer: Option<&str>,
) -> Value {
    let mut value = json!({
        "success": success,
        "transaction": transaction,
        "network": network,
    });
    if let Some(reason) = error_reason {
        value["errorReason"] = json!(reason);
    }
    if let Some(payer) = payer {
        value["payer"] = json!(payer);
    }
    value
}

/// A failed payment attempt: the standard error body plus a
/// `PAYMENT-RESPONSE` header carrying the same reason.
fn payment_failure(
    status: StatusCode,
    reason: &'static str,
    message: impl Into<String>,
    network: &str,
    transaction: &str,
) -> Response {
    let message = message.into();
    let header = settlement_response(false, Some(reason), transaction, network, None);
    let mut response = (
        status,
        Json(json!({ "error": { "code": reason, "message": message } })),
    )
        .into_response();
    response.headers_mut().insert(
        HeaderName::from_static(HEADER_PAYMENT_RESPONSE),
        header_value(&header),
    );
    if reason == "settlement_pending" {
        response.headers_mut().insert(
            axum::http::header::RETRY_AFTER,
            HeaderValue::from(RETRY_AFTER_SECS),
        );
    }
    response
}

/// Record a refusal (NEAR provider only) and answer with the standard
/// payment failure. Recording never changes the HTTP outcome.
fn refuse(
    state: &AppState,
    facts: &DecisionFacts,
    checks: CheckPlan,
    reason: &'static str,
    message: impl Into<String>,
    observed: bool,
    final_: bool,
) -> Response {
    refuse_with_settlement(
        state, facts, checks, reason, message, None, observed, final_,
    )
}

/// A refusal that also carries the observed receipt (a wrong amount or a
/// transfer that landed after expiry).
#[allow(clippy::too_many_arguments)]
fn refuse_with_settlement(
    state: &AppState,
    facts: &DecisionFacts,
    checks: CheckPlan,
    reason: &'static str,
    message: impl Into<String>,
    settlement: Option<aps_decision::Settlement>,
    observed: bool,
    final_: bool,
) -> Response {
    if state.provider_kind() == "near" {
        decision::record_rejected(state, facts, checks, reason, observed, final_, settlement);
    }
    payment_failure(
        StatusCode::PAYMENT_REQUIRED,
        reason,
        message,
        &facts.network,
        &facts.transaction,
    )
}

/// Record a still-pending decision and answer `settlement_pending`.
fn pend(
    state: &AppState,
    facts: &DecisionFacts,
    checks: CheckPlan,
    message: impl Into<String>,
    observed: bool,
) -> Response {
    if state.provider_kind() == "near" {
        decision::record_pending(state, facts, checks, "settlement_pending", observed);
    }
    payment_failure(
        StatusCode::PAYMENT_REQUIRED,
        "settlement_pending",
        message,
        &facts.network,
        &facts.transaction,
    )
}

/// The public facts a `payment.receipt` check carries.
fn receipt_params(evidence: &aps_near::TransferEvidence) -> Value {
    json!({
        "receipt_id": evidence.receipt_id,
        "executor": evidence.executor_id,
        "receiver": evidence.receiver_id,
        "amount_atomic": evidence.amount_atomic,
        "memo": evidence.memo,
        "event": "nep141.ft_transfer",
    })
}

/// One `accepts[]` entry for an issued intent.
fn requirement(config: &X402Config, intent: &DepositIntent, sku: &str) -> Value {
    json!({
        "scheme": SCHEME,
        "network": config.network,
        "amount": intent.amount.atomic().to_string(),
        "asset": config.asset,
        "payTo": intent.deposit_address,
        "maxTimeoutSeconds": config.max_timeout_secs,
        "extra": {
            "assetTransferMethod": TRANSFER_METHOD,
            "paymentFlow": PAYMENT_FLOW,
            "memo": intent.intent_id.as_str(),
            "intentId": intent.intent_id.as_str(),
            "expiresAt": intent.expires_at_unix,
            "sku": sku,
        }
    })
}

fn payment_required(config: &X402Config, intent: &DepositIntent, error: &str, sku: &str) -> Value {
    json!({
        "x402Version": X402_VERSION,
        "error": error,
        "resource": {
            "url": RESOURCE_PATH,
            "description": format!("TriagePay finding triage ({sku})"),
            "mimeType": "application/json",
            "serviceName": "TriagePay",
        },
        "accepts": [requirement(config, intent, sku)],
    })
}

/// The proof carried in `PaymentPayload.payload`.
#[derive(Debug, Clone)]
struct ProofPayload {
    accepted: Value,
    network: String,
    intent_id: String,
    tx_hash: String,
    signer_id: String,
}

fn str_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Parse a decoded `PaymentPayload`. Shape errors are 400 (malformed),
/// per the HTTP transport.
fn parse_payment_payload(payload: &Value, network: &str) -> Result<ProofPayload, Response> {
    let bad = |reason: &'static str, message: &str| {
        payment_failure(StatusCode::BAD_REQUEST, reason, message, network, "")
    };
    if !payload.is_object() {
        return Err(bad(
            "invalid_payload",
            "PaymentPayload must be a JSON object",
        ));
    }
    if payload.get("x402Version").and_then(Value::as_u64) != Some(X402_VERSION) {
        return Err(bad("invalid_x402_version", "x402Version must be 2"));
    }
    let Some(accepted) = payload.get("accepted").filter(|a| a.is_object()) else {
        return Err(bad(
            "invalid_payload",
            "PaymentPayload.accepted is required",
        ));
    };
    let Some(inner) = payload.get("payload").filter(|p| p.is_object()) else {
        return Err(bad("invalid_payload", "PaymentPayload.payload is required"));
    };
    let field = |key: &str| {
        str_at(inner, key)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let (Some(proof_network), Some(intent_id), Some(tx_hash), Some(signer_id)) = (
        field("network"),
        field("intent_id"),
        field("tx_hash"),
        field("signer_id"),
    ) else {
        return Err(bad(
            "invalid_payload",
            "payload must carry non-empty network, intent_id, tx_hash and signer_id",
        ));
    };
    Ok(ProofPayload {
        accepted: accepted.clone(),
        network: proof_network,
        intent_id,
        tx_hash,
        signer_id,
    })
}

/// Check that the accepted requirements are the ones this server
/// issued for the intent. Returns the failing reason and message.
fn check_accepted(
    config: &X402Config,
    accepted: &Value,
    memo: &str,
    pay_to: &str,
    amount: Amount,
) -> Result<(), (&'static str, String)> {
    if str_at(accepted, "scheme") != Some(SCHEME) {
        return Err((
            "invalid_scheme",
            "only the exact scheme is accepted".to_string(),
        ));
    }
    if str_at(accepted, "network") != Some(config.network.as_str()) {
        return Err((
            "invalid_network",
            format!("this server settles on {}", config.network),
        ));
    }
    let extra = accepted.get("extra").cloned().unwrap_or(Value::Null);
    if str_at(&extra, "assetTransferMethod") != Some(TRANSFER_METHOD) {
        return Err((
            "invalid_payment_requirements",
            format!("extra.assetTransferMethod must be {TRANSFER_METHOD}"),
        ));
    }
    if let Some(flow) = str_at(&extra, "paymentFlow") {
        if flow != PAYMENT_FLOW {
            return Err((
                "invalid_payment_requirements",
                "extra.paymentFlow must be upfront".to_string(),
            ));
        }
    }
    if str_at(&extra, "memo") != Some(memo) {
        return Err((
            "invalid_payment_requirements",
            "extra.memo must equal the payload intent_id".to_string(),
        ));
    }
    if str_at(accepted, "asset") != Some(config.asset.as_str()) {
        return Err((
            "invalid_payment_requirements",
            "the accepted asset is not this server's settlement asset".to_string(),
        ));
    }
    if str_at(accepted, "payTo") != Some(pay_to) {
        return Err((
            "invalid_payment_requirements",
            "the accepted payTo is not the issued payee".to_string(),
        ));
    }
    if str_at(accepted, "amount") != Some(amount.atomic().to_string().as_str()) {
        return Err((
            "invalid_payment_requirements",
            "the accepted amount is not the issued amount".to_string(),
        ));
    }
    Ok(())
}

/// `POST /v2/scan`: the paid scan behind HTTP 402.
pub async fn scan_v2(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    match scan_v2_inner(&state, &headers, &body).await {
        Ok(response) | Err(response) => response,
    }
}

async fn scan_v2_inner(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Response, Response> {
    let x402 = state.x402();
    let network = x402.config().network.clone();
    let raw = std::str::from_utf8(body)
        .map_err(|_| ApiError::validation("request body must be UTF-8 JSON").into_response())?;
    let request: Value = serde_json::from_str(raw)
        .map_err(|_| ApiError::validation("request body must be valid JSON").into_response())?;
    if !request.is_object() {
        return Err(ApiError::validation("request body must be a JSON object").into_response());
    }
    let Some(signature) = headers.get(HEADER_PAYMENT_SIGNATURE) else {
        return issue_requirement(state).await;
    };
    let decoded = signature
        .to_str()
        .map_err(|_| "the header is not ASCII".to_string())
        .and_then(decode_header)
        .map_err(|message| {
            payment_failure(
                StatusCode::BAD_REQUEST,
                "invalid_payload",
                message,
                &network,
                "",
            )
        })?;
    let proof = parse_payment_payload(&decoded, &network)?;
    if proof.network != network {
        return Err(payment_failure(
            StatusCode::PAYMENT_REQUIRED,
            "invalid_network",
            format!("this server settles on {network}"),
            &network,
            &proof.tx_hash,
        ));
    }

    // Only issued requirements get a lock: an id nobody issued must not
    // leave an entry behind.
    if !x402.knows(&proof.intent_id) {
        return Err(payment_failure(
            StatusCode::PAYMENT_REQUIRED,
            "invalid_payload",
            "unknown intent: request a fresh requirement",
            &network,
            &proof.tx_hash,
        ));
    }
    // Serialize every presentation for one intent: of two concurrent
    // presentations, exactly one claims the proof.
    let lock = x402.lock_for(&proof.intent_id);
    let _guard = lock.lock().await;

    let record = x402.book()?.intents.get(&proof.intent_id).cloned();
    let Some(mut record) = record else {
        return Err(payment_failure(
            StatusCode::PAYMENT_REQUIRED,
            "invalid_payload",
            "unknown intent: request a fresh requirement",
            &network,
            &proof.tx_hash,
        ));
    };
    // The record's fixed check list: each entry is marked only when the
    // corresponding check actually runs, so a check skipped by an earlier
    // refusal stays `not_evaluated` instead of silently passing.
    let mut checks = CheckPlan::x402();
    checks.pass("payment.payload");
    checks.pass("payment.network");
    checks.pass("payment.intent_known");
    let binding = Proof {
        tx_hash: proof.tx_hash.clone(),
        signer_id: proof.signer_id.clone(),
    };
    let mut facts = DecisionFacts {
        network: network.clone(),
        intent_id: proof.intent_id.clone(),
        payee: record.pay_to.clone(),
        asset: x402.config().asset.clone(),
        amount_atomic: record.amount.atomic().to_string(),
        memo: proof.intent_id.clone(),
        signer_id: binding.signer_id.clone(),
        payer: None,
        requirements_sha256: decision::requirements_digest(&proof.accepted),
        transaction: binding.tx_hash.clone(),
        attempt: record.attempts,
    };

    if record.caller != state.caller() {
        checks.fail("payment.caller_binding", "invalid_payload");
        return Err(refuse(
            state,
            &facts,
            checks,
            "invalid_payload",
            "the requirement was issued to a different caller",
            false,
            false,
        ));
    }
    checks.pass("payment.caller_binding");
    if let Err((reason, message)) = check_accepted(
        x402.config(),
        &proof.accepted,
        &proof.intent_id,
        &record.pay_to,
        record.amount,
    ) {
        checks.fail("payment.requirements", reason);
        return Err(refuse(state, &facts, checks, reason, message, false, false));
    }
    checks.pass("payment.requirements");
    let intent_id = IntentId::new(proof.intent_id.clone());

    // A proof already claimed for this intent: replay or refuse.
    if let Some(claimed) = &record.proof {
        if claimed.tx_hash != binding.tx_hash {
            record_foreign_proof(state, &intent_id, &binding).await;
            checks.fail("payment.replay", "proof_already_consumed");
            return Err(refuse(
                state,
                &facts,
                checks,
                "proof_already_consumed",
                "this intent is already funded by another transaction; a matching transfer \
                 in this one is recorded as an orphan deposit for operator refund",
                false,
                false,
            ));
        }
        if let Some(settled) = &record.settled {
            if settled.request == request {
                return Ok(paid_response(&settled.body, &settled.payment_response));
            }
            checks.fail("payment.replay", "proof_already_consumed");
            return Err(refuse(
                state,
                &facts,
                checks,
                "proof_already_consumed",
                "this payment proof was consumed by a different request",
                false,
                false,
            ));
        }
    }
    let consumption_key = format!("{network}:{}", binding.tx_hash);
    {
        let book = x402.book()?;
        if let Some(owner) = book.consumed.get(&consumption_key) {
            if owner != &proof.intent_id {
                checks.fail("payment.replay", "proof_already_consumed");
                return Err(refuse(
                    state,
                    &facts,
                    checks,
                    "proof_already_consumed",
                    "this transaction was already consumed by another payment",
                    false,
                    false,
                ));
            }
        }
    }
    checks.pass("payment.replay");

    // Verify and fund through the one funding path.
    let hint = (state.provider_kind() == "near").then(|| aps_near::TxHint {
        signer_id: binding.signer_id.clone(),
        tx_hash: binding.tx_hash.clone(),
    });
    let funding = if record.proof.is_some() {
        // Already funded by this proof (an earlier attempt's scan failed):
        // observe again without a new hint; the observation is final.
        observe_and_fund(state, &intent_id, &record.account, None).await
    } else {
        observe_and_fund(state, &intent_id, &record.account, hint).await
    };
    let FundingResult {
        outcome,
        intent,
        evidence,
        ..
    } = match funding {
        Ok(result) => result,
        Err(ProviderError::ProviderUnavailable) => {
            checks.unavailable("payment.receipt", "settlement_pending");
            return Err(pend(
                state,
                &facts,
                checks,
                "the chain could not be read; retry the same proof",
                false,
            ));
        }
        Err(err) => {
            // The observation itself failed (for example the ledger could
            // not record the deposit). The receipt result is unknown here,
            // so the record says `unavailable`, not `failed`.
            checks.unavailable("payment.receipt", "internal_error");
            if state.provider_kind() == "near" {
                decision::record_pending(state, &facts, checks, "internal_error", false);
            }
            return Err(payment_failure(
                StatusCode::PAYMENT_REQUIRED,
                "invalid_payload",
                err.to_string(),
                &network,
                &facts.transaction,
            ));
        }
    };
    if let Some(found) = &evidence {
        facts.payer = Some(found.payer_id.clone());
    }
    let observed_settlement = evidence.as_ref().map(|found| {
        decision::settlement_evidence(
            found,
            JobSettlement {
                state: JobState::NotSet,
                job_id: None,
                report_hash: None,
                deposit_idempotency_key: None,
            },
        )
    });
    match &outcome {
        ReconcileOutcome::Fund { .. } => {
            if let Some(found) = &evidence {
                checks.pass_with("payment.receipt", receipt_params(found));
            }
            checks.pass("payment.amount_reconciliation");
            checks.pass("ledger.deposit");
        }
        ReconcileOutcome::StillPending => {
            checks.unavailable("payment.receipt", "settlement_pending");
            return Err(pend(
                state,
                &facts,
                checks,
                "the transaction is not final yet; retry the same proof",
                true,
            ));
        }
        ReconcileOutcome::Mismatch {
            observed_amount, ..
        } => {
            match &observed_settlement {
                Some(settlement) => {
                    checks.pass_with(
                        "payment.receipt",
                        evidence.as_ref().map(receipt_params).unwrap_or(Value::Null),
                    );
                    checks.attach_receipt_evidence(&settlement.receipt_sha256);
                }
                None => checks.unavailable("payment.receipt", "receipt_not_retained"),
            }
            checks.fail("payment.amount_reconciliation", "amount_mismatch");
            return Err(refuse_with_settlement(
                state,
                &facts,
                checks,
                "amount_mismatch",
                format!(
                    "the transfer moved {} atomic units where {} were required; it is recorded \
                     as an orphan deposit for operator refund",
                    observed_amount.atomic(),
                    intent.amount.atomic()
                ),
                observed_settlement,
                true,
                true,
            ));
        }
        ReconcileOutcome::Expired => {
            if let Some(settlement) = &observed_settlement {
                checks.pass_with(
                    "payment.receipt",
                    evidence.as_ref().map(receipt_params).unwrap_or(Value::Null),
                );
                checks.attach_receipt_evidence(&settlement.receipt_sha256);
            } else {
                checks.unavailable("payment.receipt", "receipt_not_retained");
            }
            checks.fail("payment.amount_reconciliation", "requirement_expired");
            return Err(refuse_with_settlement(
                state,
                &facts,
                checks,
                "requirement_expired",
                "the requirement expired before a final payment was observed",
                observed_settlement,
                true,
                false,
            ));
        }
        ReconcileOutcome::Rejected { reason } => {
            checks.fail("payment.receipt", "invalid_transaction_state");
            return Err(refuse(
                state,
                &facts,
                checks,
                "invalid_transaction_state",
                format!("the payment transaction failed: {reason}"),
                true,
                true,
            ));
        }
    }

    // Claim the proof atomically (under the intent lock and the book lock).
    {
        let mut book = x402.book()?;
        if let Some(owner) = book.consumed.get(&consumption_key) {
            if owner != &proof.intent_id {
                return Err(refuse(
                    state,
                    &facts,
                    checks,
                    "proof_already_consumed",
                    "this transaction was already consumed by another payment",
                    false,
                    false,
                ));
            }
        }
        book.consumed
            .insert(consumption_key.clone(), proof.intent_id.clone());
        record.proof = Some(binding.clone());
        book.intents.insert(proof.intent_id.clone(), record.clone());
    }

    run_paid_scan(
        state,
        raw,
        &request,
        &proof.intent_id,
        record,
        &binding,
        facts,
        checks,
        evidence,
    )
    .await
}

/// Reserve, scan and settle for a funded intent; record the response for
/// idempotent replay, and build the decision record from the real job
/// outcome (NEAR provider only).
#[allow(clippy::too_many_arguments)]
async fn run_paid_scan(
    state: &AppState,
    raw: &str,
    request: &Value,
    intent_id: &str,
    mut record: IntentRecord,
    binding: &Proof,
    facts: DecisionFacts,
    mut checks: CheckPlan,
    evidence: Option<aps_near::TransferEvidence>,
) -> Result<Response, Response> {
    let x402 = state.x402();
    let network = x402.config().network.clone();
    let recording = state.provider_kind() == "near";
    let deposit_key = format!("intent:{intent_id}");
    let payer = facts
        .payer
        .clone()
        .unwrap_or_else(|| binding.signer_id.clone());
    if record.attempts >= MAX_SCAN_ATTEMPTS {
        if let (true, Some(found)) = (recording, &evidence) {
            checks.unavailable("service.settlement", "attempt_limit");
            let settlement = decision::settlement_evidence(
                found,
                JobSettlement {
                    state: JobState::NotSet,
                    job_id: None,
                    report_hash: None,
                    deposit_idempotency_key: Some(deposit_key),
                },
            );
            checks.attach_receipt_evidence(&settlement.receipt_sha256);
            decision::record_authorized(
                state,
                &facts,
                checks,
                settlement,
                LifecycleState::Verified,
            );
        }
        return Err(ApiError::conflict(
            "attempt_limit",
            format!(
                "this payment already started {MAX_SCAN_ATTEMPTS} scans that did not complete; \
                 it is kept for an operator refund"
            ),
        )
        .into_response());
    }
    let idem = format!("x402:{intent_id}:{}", record.attempts);
    let job = {
        let mut ledger = state.write_ledger().await;
        match ledger.reserve(
            state.caller(),
            &record.account,
            state.scan_launcher().sku(),
            record.amount,
            &idem,
        ) {
            Ok(reservation) => {
                if let Err(err) = state.register_job(&reservation.job_id) {
                    Err(err.into_response())
                } else if let Err(err) = ledger.start(&reservation.job_id) {
                    Err(ApiError::from(err).into_response())
                } else {
                    Ok(reservation.job_id)
                }
            }
            Err(err) => Err(ApiError::from(err).into_response()),
        }
    };
    let job = match job {
        Ok(job) => job,
        Err(response) => {
            if let (true, Some(found)) = (recording, &evidence) {
                checks.fail("service.settlement", "reservation_failed");
                let settlement = decision::settlement_evidence(
                    found,
                    JobSettlement {
                        state: JobState::NotSet,
                        job_id: None,
                        report_hash: None,
                        deposit_idempotency_key: Some(deposit_key),
                    },
                );
                checks.attach_receipt_evidence(&settlement.receipt_sha256);
                decision::record_authorized(
                    state,
                    &facts,
                    checks,
                    settlement,
                    LifecycleState::Verified,
                );
            }
            return Err(response);
        }
    };

    let outcome = state.scan_launcher().launch(raw).await;
    let (report, content_hash) = match outcome {
        Ok(ScanOutcome::Report {
            report,
            content_hash,
        }) => (report, content_hash),
        Ok(ScanOutcome::InvalidInput { errors }) => {
            release_job(
                state,
                &job,
                &mut record,
                intent_id,
                "envelope failed validation",
            )
            .await?;
            if let (true, Some(found)) = (recording, &evidence) {
                checks.fail("service.settlement", "envelope_invalid");
                let settlement = decision::settlement_evidence(
                    found,
                    JobSettlement {
                        state: JobState::Refunded,
                        job_id: Some(job.to_string()),
                        report_hash: None,
                        deposit_idempotency_key: Some(deposit_key),
                    },
                );
                checks.attach_receipt_evidence(&settlement.receipt_sha256);
                decision::record_authorized(
                    state,
                    &facts,
                    checks,
                    settlement,
                    LifecycleState::Verified,
                );
            }
            let joined: String = errors
                .iter()
                .map(|e| e.chars().take(120).collect::<String>())
                .collect::<Vec<_>>()
                .join("; ")
                .chars()
                .take(500)
                .collect();
            return Err(ApiError::validation(format!(
                "envelope failed validation: {joined}; the payment is retained - retry with the \
                 same PAYMENT-SIGNATURE and a corrected body"
            ))
            .into_response());
        }
        Err(err) => {
            release_job(state, &job, &mut record, intent_id, "scanner failure").await?;
            if let (true, Some(found)) = (recording, &evidence) {
                checks.fail("service.settlement", "scanner_failure");
                let settlement = decision::settlement_evidence(
                    found,
                    JobSettlement {
                        state: JobState::Refunded,
                        job_id: Some(job.to_string()),
                        report_hash: None,
                        deposit_idempotency_key: Some(deposit_key),
                    },
                );
                checks.attach_receipt_evidence(&settlement.receipt_sha256);
                decision::record_authorized(
                    state,
                    &facts,
                    checks,
                    settlement,
                    LifecycleState::Verified,
                );
            }
            return Err(ApiError::internal(format!(
                "{}; the payment is retained - retry with the same PAYMENT-SIGNATURE",
                crate::scan::bridge_failure_message(&err)
            ))
            .into_response());
        }
    };
    let hash = ReportHash::from_hex(&content_hash).map_err(|_| {
        ApiError::internal("scanner produced an invalid report hash").into_response()
    })?;
    let settlement = {
        let mut ledger = state.write_ledger().await;
        match ledger.settle(&job, hash) {
            Ok(settlement) => settlement,
            Err(err) => {
                if let (true, Some(found)) = (recording, &evidence) {
                    checks.fail("service.settlement", "settlement_failed");
                    let receipt_settlement = decision::settlement_evidence(
                        found,
                        JobSettlement {
                            state: JobState::NotSet,
                            job_id: Some(job.to_string()),
                            report_hash: None,
                            deposit_idempotency_key: Some(deposit_key),
                        },
                    );
                    checks.attach_receipt_evidence(&receipt_settlement.receipt_sha256);
                    decision::record_authorized(
                        state,
                        &facts,
                        checks,
                        receipt_settlement,
                        LifecycleState::Verified,
                    );
                }
                return Err(ApiError::from(err).into_response());
            }
        }
    };
    let amount = record.amount;
    let mut payment_response =
        settlement_response(true, None, &binding.tx_hash, &network, Some(&payer));
    payment_response["amount"] = json!(amount.atomic().to_string());
    payment_response["extensions"] = json!({
        "aps-ledger": {
            "intentId": intent_id,
            "jobId": job.to_string(),
            "reportHash": content_hash.clone(),
        }
    });
    let decision = if let (true, Some(found)) = (recording, &evidence) {
        checks.pass("service.settlement");
        let receipt_settlement = decision::settlement_evidence(
            found,
            JobSettlement {
                state: JobState::Settled,
                job_id: Some(job.to_string()),
                report_hash: Some(content_hash.clone()),
                deposit_idempotency_key: Some(deposit_key),
            },
        );
        checks.attach_receipt_evidence(&receipt_settlement.receipt_sha256);
        Some(decision::record_authorized(
            state,
            &facts,
            checks,
            receipt_settlement,
            LifecycleState::Settled,
        ))
    } else {
        None
    };
    let mut body = json!({
        "report": report,
        "settlement": SettlementJson::from(settlement),
        "payment": {
            "intent_id": intent_id,
            "network": network,
            "transaction": binding.tx_hash,
            "signer_id": binding.signer_id,
            "payer": payer,
            "amount": AmountJson::from(amount),
            "job_id": job.to_string(),
        },
    });
    if let Some(decision) = decision {
        body["payment_decision"] = decision;
    }
    record.settled = Some(Settled {
        request: request.clone(),
        body: body.clone(),
        payment_response: payment_response.clone(),
    });
    x402.book()?.intents.insert(intent_id.to_string(), record);
    Ok(paid_response(&body, &payment_response))
}

/// Refund a job whose scan did not complete and count the attempt; the
/// funded credit stays in the x402 account for a retry with the same
/// proof.
async fn release_job(
    state: &AppState,
    job: &aps_core::JobId,
    record: &mut IntentRecord,
    intent_id: &str,
    reason: &str,
) -> Result<(), Response> {
    {
        let mut ledger = state.write_ledger().await;
        ledger
            .refund(job, reason)
            .map_err(|err| ApiError::from(err).into_response())?;
    }
    record.attempts += 1;
    state
        .x402()
        .book()?
        .intents
        .insert(intent_id.to_string(), record.clone());
    Ok(())
}

fn paid_response(body: &Value, payment_response: &Value) -> Response {
    let mut response = (StatusCode::OK, Json(body.clone())).into_response();
    response.headers_mut().insert(
        HeaderName::from_static(HEADER_PAYMENT_RESPONSE),
        header_value(payment_response),
    );
    response
}

async fn record_foreign_proof(state: &AppState, intent_id: &IntentId, proof: &Proof) {
    if state.provider_kind() != "near" {
        return;
    }
    let hint = aps_near::TxHint {
        signer_id: proof.signer_id.clone(),
        tx_hash: proof.tx_hash.clone(),
    };
    // Best effort: a failed probe changes nothing about the funding. The
    // chain read runs with the provider lock released.
    crate::payment::probe_unlocked(state, intent_id, hint).await;
}

/// No payment header: create a fresh deposit intent and answer 402.
async fn issue_requirement(state: &AppState) -> Result<Response, Response> {
    let x402 = state.x402();
    let config = x402.config().clone();
    let now = unix_now();
    prune_expired(state, now).await;
    let create = CreateIntent {
        asset_id: AssetId::new(config.asset.clone()),
        amount: config.price,
        expires_at_unix: now.saturating_add(config.max_timeout_secs),
    };
    let intent = {
        let mut provider = state.payment().lock().await;
        provider.sync_clock(now);
        provider.create_intent(create, None).await.map_err(|err| {
            ApiError::internal(format!("cannot issue a payment requirement: {err}")).into_response()
        })?
    };
    let account = format!("x402:{}", state.caller());
    state
        .register_intent(&intent.intent_id, &account)
        .map_err(IntoResponse::into_response)?;
    x402.book()?.intents.insert(
        intent.intent_id.to_string(),
        IntentRecord {
            caller: state.caller().to_string(),
            account,
            amount: intent.amount,
            pay_to: intent.deposit_address.clone(),
            expires_at_unix: intent.expires_at_unix,
            proof: None,
            attempts: 0,
            settled: None,
        },
    );
    let required = payment_required(
        &config,
        &intent,
        "PAYMENT-SIGNATURE header is required",
        state.scan_launcher().sku(),
    );
    let mut response = (
        StatusCode::PAYMENT_REQUIRED,
        Json(json!({
            "error": {
                "code": "payment_required",
                "message": "pay the requirement in the PAYMENT-REQUIRED header, then retry with PAYMENT-SIGNATURE",
            },
            "payment_required": required,
        })),
    )
        .into_response();
    response.headers_mut().insert(
        HeaderName::from_static(HEADER_PAYMENT_REQUIRED),
        header_value(&required),
    );
    Ok(response)
}

// ----- facilitator endpoints ------------------------------------------------

/// `GET /x402/supported` (core spec 7.3).
pub async fn supported(State(state): State<AppState>) -> Json<Value> {
    let config = state.x402().config().clone();
    Json(json!({
        "kinds": [{
            "x402Version": X402_VERSION,
            "scheme": SCHEME,
            "network": config.network,
            "extra": {
                "assetTransferMethod": TRANSFER_METHOD,
                "paymentFlow": PAYMENT_FLOW,
                "asset": config.asset,
            }
        }],
        "extensions": [],
        "signers": {},
    }))
}

struct FacilitatorOk {
    tx_hash: String,
    payer: String,
    amount: String,
    memo: String,
}

/// Validate a facilitator request and verify its proof on chain.
/// Read-only. The error carries (reason, transaction).
async fn facilitator_check(
    state: &AppState,
    request: &Value,
) -> Result<FacilitatorOk, (&'static str, String)> {
    let x402 = state.x402();
    let config = x402.config();
    if request.get("x402Version").and_then(Value::as_u64) != Some(X402_VERSION) {
        return Err(("invalid_x402_version", String::new()));
    }
    let requirements = request
        .get("paymentRequirements")
        .filter(|r| r.is_object())
        .ok_or(("invalid_payment_requirements", String::new()))?;
    let payload = request
        .get("paymentPayload")
        .ok_or(("invalid_payload", String::new()))?;
    let proof = parse_payment_payload(payload, &config.network)
        .map_err(|_| ("invalid_payload", String::new()))?;
    let tx = proof.tx_hash.clone();
    if proof.network != config.network {
        return Err(("invalid_network", tx));
    }
    let memo = str_at(requirements.get("extra").unwrap_or(&Value::Null), "memo")
        .filter(|m| !m.is_empty())
        .ok_or(("invalid_payment_requirements", tx.clone()))?
        .to_string();
    let pay_to = str_at(requirements, "payTo")
        .filter(|p| !p.is_empty())
        .ok_or(("invalid_payment_requirements", tx.clone()))?
        .to_string();
    let amount: u128 = str_at(requirements, "amount")
        .and_then(|a| a.parse().ok())
        .ok_or(("invalid_payment_requirements", tx.clone()))?;
    let asset = str_at(requirements, "asset")
        .filter(|a| !a.is_empty())
        .ok_or(("invalid_payment_requirements", tx.clone()))?
        .to_string();
    // The presented `accepted` must be exactly the requirements under
    // verification (the facilitator verifies one bound pair).
    let facilitator_config = X402Config {
        network: config.network.clone(),
        asset: asset.clone(),
        price: Amount::from_atomic(amount),
        max_timeout_secs: config.max_timeout_secs,
        prune_interval_secs: config.prune_interval_secs,
    };
    if let Err((reason, _)) = check_accepted(
        &facilitator_config,
        requirements,
        &memo,
        &pay_to,
        Amount::from_atomic(amount),
    ) {
        return Err((reason, tx));
    }
    if proof.accepted != *requirements {
        return Err(("invalid_payment_requirements", tx));
    }
    if proof.intent_id != memo {
        return Err(("invalid_payload", tx));
    }
    // Intents issued by this server's own /v2/scan are settled there
    // only: a third party cannot consume their proofs here first.
    if x402
        .book()
        .map(|book| book.intents.contains_key(&memo))
        .unwrap_or(true)
    {
        return Err(("invalid_payment_requirements", tx));
    }
    let rpc = state
        .with_payment(|provider| provider.near_rpc())
        .await
        .ok_or(("invalid_network", tx.clone()))?;
    let intent = DepositIntent {
        intent_id: IntentId::new(memo.clone()),
        deposit_address: pay_to,
        asset_id: AssetId::new(asset),
        amount: Amount::from_atomic(amount),
        expires_at_unix: u64::MAX,
        status: aps_payment::IntentStatus::Pending,
    };
    let hint = aps_near::TxHint {
        signer_id: proof.signer_id.clone(),
        tx_hash: proof.tx_hash.clone(),
    };
    let check =
        tokio::task::spawn_blocking(move || aps_near::verify_tx_receipts(rpc, &intent, &hint))
            .await
            .map_err(|_| ("unexpected_verify_error", tx.clone()))?
            .map_err(|err| match err {
                ProviderError::ProviderUnavailable => ("settlement_pending", tx.clone()),
                _ => ("unexpected_verify_error", tx.clone()),
            })?;
    match check.verification {
        aps_near::Verification::Confirmed { amount_atomic, .. } => {
            if amount_atomic != amount.to_string() {
                return Err(("amount_mismatch", tx));
            }
            let payer = check
                .evidence
                .map(|e| e.payer_id)
                .unwrap_or_else(|| proof.signer_id.clone());
            Ok(FacilitatorOk {
                tx_hash: tx,
                payer,
                amount: amount_atomic,
                memo,
            })
        }
        aps_near::Verification::NotFinalYet => Err(("settlement_pending", tx)),
        aps_near::Verification::Failed(_) => Err(("invalid_transaction_state", tx)),
        aps_near::Verification::StructuralMismatch(_) => Err(("invalid_payload", tx)),
    }
}

fn parse_facilitator_body(body: &[u8]) -> Result<Value, Response> {
    let request: Value = serde_json::from_slice(body).map_err(|_| {
        ApiError::validation("request body must be a JSON facilitator request").into_response()
    })?;
    if !request.is_object() {
        return Err(ApiError::validation("request body must be a JSON object").into_response());
    }
    Ok(request)
}

/// `POST /x402/verify` (core spec 7.1): read-only verification of a
/// near-tx-proof payment against third-party requirements.
pub async fn verify(State(state): State<AppState>, body: Bytes) -> Response {
    let request = match parse_facilitator_body(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let consumed = |tx: &str| {
        state
            .x402()
            .book()
            .map(|book| {
                book.consumed
                    .contains_key(&format!("{}:{tx}", state.x402().config().network))
            })
            .unwrap_or(false)
    };
    let value = match facilitator_check(&state, &request).await {
        Ok(ok) if consumed(&ok.tx_hash) => json!({
            "isValid": false,
            "invalidReason": "proof_already_consumed",
            "payer": ok.payer,
        }),
        Ok(ok) => json!({ "isValid": true, "payer": ok.payer }),
        Err((reason, _)) => json!({ "isValid": false, "invalidReason": reason }),
    };
    Json(value).into_response()
}

/// `POST /x402/settle` (core spec 7.2): for a client-submitted proof,
/// settle validates the proof and binds it by consuming its key
/// (`<network>:<tx_hash>`). Of two settles of one proof, exactly one
/// succeeds.
pub async fn settle(State(state): State<AppState>, body: Bytes) -> Response {
    let request = match parse_facilitator_body(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let network = state.x402().config().network.clone();
    let value = match facilitator_check(&state, &request).await {
        Ok(ok) => {
            let key = format!("{network}:{}", ok.tx_hash);
            let claimed = match state.x402().book() {
                Ok(mut book) => match book.consumed.entry(key) {
                    std::collections::hash_map::Entry::Occupied(_) => false,
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(format!("facilitator:{}", ok.memo));
                        true
                    }
                },
                Err(response) => return response,
            };
            if claimed {
                let mut value =
                    settlement_response(true, None, &ok.tx_hash, &network, Some(&ok.payer));
                value["amount"] = json!(ok.amount);
                value
            } else {
                settlement_response(
                    false,
                    Some("proof_already_consumed"),
                    &ok.tx_hash,
                    &network,
                    Some(&ok.payer),
                )
            }
        }
        Err((reason, tx)) => settlement_response(false, Some(reason), &tx, &network, None),
    };
    Json(value).into_response()
}
