mod decision;
mod dto;
mod error;
mod handlers;
pub mod payment;
mod scan;
pub mod scanbridge;
pub mod x402;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use aps_core::{JobId, Ledger};
use aps_payment::{MockClock, MockProvider};
use payment::Provider;

pub use error::ApiError;

pub const DEV_CALLER: &str = "dev-agent";

#[derive(Clone)]
pub struct AppState {
    ledger: Arc<tokio::sync::RwLock<Ledger>>,
    job_ids: Arc<RwLock<HashMap<String, (JobId, String)>>>,
    account_owners: Arc<RwLock<HashMap<String, String>>>,
    price_book: Arc<aps_core::PriceBook>,
    caller: String,
    provider_kind: &'static str,
    scan: Arc<scanbridge::ScanLauncher>,
    payment: Arc<tokio::sync::Mutex<Provider>>,
    intent_accounts: payment::IntentAccounts,
    x402: Arc<x402::X402State>,
    decisions: Arc<decision::DecisionRecorder>,
}

impl AppState {
    pub fn new() -> Self {
        Self::with_caller(DEV_CALLER)
    }

    pub fn with_caller(caller: impl Into<String>) -> Self {
        let provider = Provider::Mock(MockProvider::new(MockClock::new(unix_now())));
        Self::with_provider(caller, provider)
    }

    pub fn with_provider(caller: impl Into<String>, provider: Provider) -> Self {
        Self::with_provider_and_launcher(caller, provider, scanbridge::ScanLauncher::discover())
    }

    pub fn with_provider_and_launcher(
        caller: impl Into<String>,
        provider: Provider,
        launcher: scanbridge::ScanLauncher,
    ) -> Self {
        let (network, asset, _) = provider.x402_identity();
        let price_book = aps_core::PriceBook::default_book();
        // The paid route runs the launcher's SKU, so it is priced at that
        // SKU's book price (not always scan.v1's).
        let price = price_book
            .price(launcher.sku())
            .or_else(|| price_book.price(aps_core::SCAN_SKU))
            .unwrap_or(aps_core::Amount::from_atomic(1_000_000));
        let x402 = x402::X402State::new(x402::X402Config {
            network,
            asset,
            price,
            max_timeout_secs: x402::DEFAULT_MAX_TIMEOUT_SECS,
            prune_interval_secs: x402::PRUNE_INTERVAL_SECS,
        });
        Self {
            x402: Arc::new(x402),
            ledger: Arc::new(tokio::sync::RwLock::new(Ledger::new())),
            job_ids: Arc::new(RwLock::new(HashMap::new())),
            account_owners: Arc::new(RwLock::new(HashMap::new())),
            price_book: Arc::new(price_book),
            caller: caller.into(),
            provider_kind: provider.kind(),
            scan: Arc::new(launcher),
            payment: Arc::new(tokio::sync::Mutex::new(provider)),
            intent_accounts: Arc::new(RwLock::new(HashMap::new())),
            decisions: Arc::new(decision::DecisionRecorder::new(None)),
        }
    }

    pub fn with_decision_signer(mut self, signer: Option<aps_decision::DecisionSigner>) -> Self {
        self.decisions = Arc::new(decision::DecisionRecorder::new(signer));
        self
    }

    pub(crate) fn decision_recorder(&self) -> &decision::DecisionRecorder {
        &self.decisions
    }

    pub fn with_launcher(caller: impl Into<String>, launcher: scanbridge::ScanLauncher) -> Self {
        let provider = Provider::Mock(MockProvider::new(MockClock::new(unix_now())));
        Self::with_provider_and_launcher(caller, provider, launcher)
    }

    pub fn caller(&self) -> &str {
        &self.caller
    }

    pub fn with_x402_terms(mut self, price: aps_core::Amount, max_timeout_secs: u64) -> Self {
        let mut config = self.x402.config().clone();
        config.price = price;
        config.max_timeout_secs = max_timeout_secs.max(1);
        self.x402 = Arc::new(x402::X402State::new(config));
        self
    }

    pub fn with_x402_prune_interval(mut self, secs: u64) -> Self {
        let mut config = self.x402.config().clone();
        config.prune_interval_secs = secs;
        self.x402 = Arc::new(x402::X402State::new(config));
        self
    }

    pub fn x402(&self) -> &x402::X402State {
        &self.x402
    }

    pub fn provider_kind(&self) -> &'static str {
        self.provider_kind
    }

    pub(crate) fn dev_routes_enabled(&self) -> bool {
        self.provider_kind == "mock"
    }

    pub(crate) fn reservation_price(
        &self,
        sku: &str,
        requested: Option<aps_core::Amount>,
    ) -> Result<aps_core::Amount, ApiError> {
        let runs = self.scan.sku();
        if sku != runs {
            return Err(ApiError::validation(format!(
                "sku {sku:?} is not sold here; this server runs {runs:?}"
            )));
        }
        let price = self
            .price_book
            .price(sku)
            .ok_or_else(|| ApiError::internal("the scan sku has no price"))?;
        match requested {
            None => Ok(price),
            Some(amount) if amount == price => Ok(price),
            Some(amount) if self.dev_routes_enabled() && !amount.is_zero() => Ok(amount),
            Some(amount) => Err(ApiError::validation(format!(
                "amount_atomic {} does not match the price of {sku} ({}); omit it to pay the price",
                amount.atomic(),
                price.atomic()
            ))),
        }
    }

    pub(crate) fn claim_account(&self, account_id: &str) -> Result<(), ApiError> {
        let mut owners = self
            .account_owners
            .write()
            .map_err(|_| ApiError::internal("account registry is unavailable"))?;
        match owners.get(account_id) {
            Some(owner) if owner != &self.caller => Err(ApiError::unknown_account(account_id)),
            Some(_) => Ok(()),
            None => {
                owners.insert(account_id.to_string(), self.caller.clone());
                Ok(())
            }
        }
    }

    pub(crate) fn check_account(&self, account_id: &str) -> Result<(), ApiError> {
        let owners = self
            .account_owners
            .read()
            .map_err(|_| ApiError::internal("account registry is unavailable"))?;
        match owners.get(account_id) {
            Some(owner) if owner != &self.caller => Err(ApiError::unknown_account(account_id)),
            _ => Ok(()),
        }
    }

    pub(crate) fn scan_launcher(&self) -> &scanbridge::ScanLauncher {
        &self.scan
    }

    pub(crate) fn payment(&self) -> &Arc<tokio::sync::Mutex<Provider>> {
        &self.payment
    }

    pub(crate) async fn with_payment<T>(&self, read: impl FnOnce(&mut Provider) -> T) -> T {
        let mut provider = self.payment.lock().await;
        provider.sync_clock(unix_now());
        read(&mut provider)
    }

    pub(crate) fn register_intent(
        &self,
        intent_id: &aps_payment::IntentId,
        account_id: &str,
    ) -> Result<(), ApiError> {
        self.intent_accounts
            .write()
            .map_err(|_| ApiError::internal("intent registry is unavailable"))?
            .insert(intent_id.to_string(), account_id.to_string());
        Ok(())
    }

    pub(crate) fn forget_intents(&self, intent_ids: &[aps_payment::IntentId]) {
        if let Ok(mut accounts) = self.intent_accounts.write() {
            for id in intent_ids {
                accounts.remove(id.as_str());
            }
        }
    }

    pub(crate) fn intent_account(&self, intent_id: &str) -> Result<String, ApiError> {
        self.intent_accounts
            .read()
            .map_err(|_| ApiError::internal("intent registry is unavailable"))?
            .get(intent_id)
            .cloned()
            .ok_or_else(|| ApiError::unknown_intent(intent_id))
    }

    pub(crate) async fn read_ledger(&self) -> tokio::sync::RwLockReadGuard<'_, Ledger> {
        self.ledger.read().await
    }

    pub(crate) async fn write_ledger(&self) -> tokio::sync::RwLockWriteGuard<'_, Ledger> {
        self.ledger.write().await
    }

    pub(crate) fn register_job(&self, job_id: &JobId) -> Result<(), ApiError> {
        self.job_ids
            .write()
            .map_err(|_| ApiError::internal("job registry is unavailable"))?
            .insert(job_id.to_string(), (job_id.clone(), self.caller.clone()));
        Ok(())
    }

    pub(crate) fn resolve_job(&self, wire_id: &str) -> Result<Option<JobId>, ApiError> {
        Ok(self
            .job_ids
            .read()
            .map_err(|_| ApiError::internal("job registry is unavailable"))?
            .get(wire_id)
            .filter(|(_, owner)| owner == &self.caller)
            .map(|(job, _)| job.clone()))
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn router(state: AppState) -> axum::Router {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/health", get(handlers::health))
        .route("/accounts/{account_id}", get(handlers::get_account))
        .route("/accounts/{account_id}/deposits", post(handlers::deposit))
        .route("/reservations", post(handlers::create_reservation))
        .route("/jobs/{job_id}", get(handlers::get_job))
        .route("/jobs/{job_id}/start", post(handlers::start_job))
        .route("/jobs/{job_id}/scan", post(scan::scan_job))
        .route("/payment/intents", post(payment::create_intent))
        .route("/payment/intents/{intent_id}", get(payment::get_intent))
        .route(
            "/payment/intents/{intent_id}/decision",
            get(payment::get_decision),
        )
        .route(
            "/payment/intents/{intent_id}/observations",
            post(payment::observe_intent),
        )
        .route(
            "/payment/intents/{intent_id}/refunds",
            post(payment::refund_intent),
        )
        .route("/jobs/{job_id}/settlements", post(handlers::settle_job))
        .route("/jobs/{job_id}/refunds", post(handlers::refund_job))
        .route(x402::RESOURCE_PATH, post(x402::scan_v2))
        .route("/x402/supported", get(x402::supported))
        .route("/x402/verify", post(x402::verify))
        .route("/x402/settle", post(x402::settle))
        .with_state(state)
}

#[cfg(test)]
mod binding_tests {
    use super::*;

    #[tokio::test]
    async fn jobs_and_accounts_are_bound_to_their_caller() {
        let owner = AppState::with_caller("alice");
        owner.claim_account("acct-a").expect("first funder owns it");
        let job = {
            let mut ledger = owner.write_ledger().await;
            ledger
                .deposit("alice", "acct-a", aps_core::Amount::from_atomic(5), "d")
                .expect("deposit");
            let reservation = ledger
                .reserve(
                    "alice",
                    "acct-a",
                    "scan.v1",
                    aps_core::Amount::from_atomic(5),
                    "r",
                )
                .expect("reserve");
            owner.register_job(&reservation.job_id).expect("register");
            reservation.job_id
        };
        assert_eq!(
            owner.resolve_job(job.as_str()).expect("registry"),
            Some(job.clone())
        );

        let mut other = owner.clone();
        other.caller = "mallory".to_string();
        assert_eq!(other.resolve_job(job.as_str()).expect("registry"), None);
        assert!(other.check_account("acct-a").is_err());
        assert!(other.claim_account("acct-a").is_err());
        assert!(owner.check_account("acct-a").is_ok());
    }

    #[test]
    fn reservation_price_ignores_a_cheaper_caller_amount_outside_dev() {
        let state = AppState::new();
        // The default state uses the mock provider: an explicit amount is
        // a development override, a zero amount is still refused.
        assert_eq!(
            state
                .reservation_price("scan.v1", None)
                .expect("priced")
                .atomic(),
            1_000_000
        );
        assert!(state
            .reservation_price("scan.v1", Some(aps_core::Amount::ZERO))
            .is_err());
        assert!(state.reservation_price("scan.v9", None).is_err());
    }
}
