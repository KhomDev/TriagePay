#![warn(clippy::pedantic)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::module_name_repetitions,
    clippy::must_use_candidate,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::too_many_lines
)]

pub mod events;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;

use events::{ReleaseStatus, TokenBalance, WalletEvent};
use near_sdk::json_types::{U128, U64};
use near_sdk::store::LookupMap;
use near_sdk::{
    assert_one_yocto, env, ext_contract, near, AccountId, BorshStorageKey, Gas, NearToken,
    PanicOnDefault, Promise, PromiseError, PromiseOrValue,
};
use policy_core::{
    next_window_start, window_index, AgentPolicy, HoldQuota, PolicyError, ReleaseOutcome,
    Reservation, WalletGate, MAX_DAILY_HOLDS_PER_AGENT, MAX_OPEN_HOLDS_PER_AGENT, MAX_PAYEES,
};

pub const ERR_NOT_OWNER: &str = "ERR_NOT_OWNER";
pub const ERR_DEPOSIT_NOT_ZERO: &str = "ERR_DEPOSIT_NOT_ZERO";
pub const ERR_INSUFFICIENT_GAS: &str = "ERR_INSUFFICIENT_GAS";
pub const ERR_MEMO_TOO_LONG: &str = "ERR_MEMO_TOO_LONG";
pub const ERR_TOO_MANY_TOKENS: &str = "ERR_TOO_MANY_TOKENS";
pub const ERR_SELF_ACCOUNT: &str = "ERR_SELF_ACCOUNT";
pub const ERR_INIT_NOT_ALLOWED: &str = "ERR_INIT_NOT_ALLOWED";
pub const ERR_NOT_PAUSED: &str = "ERR_NOT_PAUSED";
pub const ERR_REVIEW_QUEUE_FULL: &str = "ERR_REVIEW_QUEUE_FULL";
pub const ERR_NOT_PENDING: &str = "ERR_NOT_PENDING";

pub const MAX_PENDING: usize = 8;
pub const REASON_NEW_PAYEE: &str = "new_payee";
pub const REASON_ABOVE_THRESHOLD: &str = "above_threshold";

pub const MAX_MEMO_LEN: usize = 256;
pub const MAX_TOKENS: usize = 8;

pub const USDC_MAINNET: &str = "17208628f84f5d6ad33f0da3bbbeb27ffcb398eac501a31bd6ad2011e36133a1";
pub const WRAP_NEAR: &str = "wrap.near";
pub const BETA_USDC_CAP: u128 = 100_000_000;
pub const BETA_WNEAR_CAP: u128 = 10_000_000_000_000_000_000_000_000;
pub const HOLD_TTL_NS: u64 = 24 * 60 * 60 * 1_000_000_000;

pub const ERR_AMBIGUOUS_LIMITS: &str = "ERR_AMBIGUOUS_LIMITS";
pub const ERR_BETA_CAP: &str = "ERR_BETA_CAP";
pub const ERR_TOKEN_LIMITS_UNSET: &str = "ERR_TOKEN_LIMITS_UNSET";

pub const GAS_FT_TRANSFER: Gas = Gas::from_tgas(15);
pub const GAS_CALLBACK: Gas = Gas::from_tgas(10);
pub const GAS_MIN_PREPAID: Gas = Gas::from_tgas(35);
pub const GAS_BALANCE_QUERY: Gas = Gas::from_tgas(5);
pub const GAS_CLOSE_CALLBACK: Gas = Gas::from_tgas(15);
pub const GAS_CLOSE_OVERHEAD: Gas = Gas::from_tgas(10);
const MAX_BALANCE_RESULT_LEN: usize = 48;

const ONE_YOCTO: NearToken = NearToken::from_yoctonear(1);

#[ext_contract(ext_ft)]
pub trait FungibleToken {
    fn ft_transfer(&mut self, receiver_id: AccountId, amount: U128, memo: Option<String>);
    fn ft_balance_of(&self, account_id: AccountId) -> U128;
}

#[near]
#[derive(BorshStorageKey)]
enum StorageKey {
    Agents,
    Pending,
}

#[near(serializers = [borsh, json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBudget {
    pub token: AccountId,
    per_call_max: u128,
    daily_max: u128,
    spent_in_window: u128,
    window_index: u64,
}

#[near(serializers = [borsh])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAgent {
    payees: Vec<AccountId>,
    active: bool,
    holds_open: u32,
    holds_created: u32,
    holds_window: u64,
    budgets: Vec<TokenBudget>,
}

#[near(serializers = [borsh])]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TokenCap {
    token: AccountId,
    max_balance: u128,
    // Counts ft_transfer_call deposits only. Not a balance: ask the token with ft_balance_of.
    custody: u128,
}

impl StoredAgent {
    fn budget(&self, token: &AccountId) -> Option<&TokenBudget> {
        self.budgets.iter().find(|b| &b.token == token)
    }

    fn hold_quota(&self) -> HoldQuota {
        HoldQuota::from_parts(self.holds_open, self.holds_created, self.holds_window)
    }

    fn store_quota(&mut self, quota: HoldQuota) {
        self.holds_open = quota.open();
        self.holds_created = quota.created_in_window();
        self.holds_window = quota.window_index();
    }

    fn allows_payee(&self, payee: &str) -> bool {
        self.payees.iter().any(|p| p.as_str() == payee)
    }
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentView {
    pub per_call_max: U128,
    pub daily_max: U128,
    pub payees: Vec<AccountId>,
    pub active: bool,
    pub spent_in_window: U128,
    pub remaining: U128,
    pub window_index: U64,
    pub resets_at_ns: U64,
    pub budgets: Vec<TokenBudgetView>,
    pub open_holds: u32,
    pub holds_today: u32,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBudgetView {
    pub token: AccountId,
    pub per_call_max: U128,
    pub daily_max: U128,
    pub spent_in_window: U128,
    pub remaining: U128,
    pub window_index: U64,
}

#[near(serializers = [borsh, json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPayment {
    pub agent_id: AccountId,
    pub token: AccountId,
    pub receiver_id: AccountId,
    pub amount: u128,
    pub memo: Option<String>,
    pub reason: String,
    pub window_index: u64,
    pub created_at_ns: u64,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingView {
    pub payment_id: U64,
    pub agent_id: AccountId,
    pub token: AccountId,
    pub receiver_id: AccountId,
    pub amount: U128,
    pub memo: Option<String>,
    pub reason: String,
    pub window_index: U64,
    pub created_at_ns: U64,
    pub expires_at_ns: U64,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepositCapView {
    pub token: AccountId,
    pub max_balance: U128,
    pub custody: U128,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewView {
    pub approval_threshold: U128,
    pub review_unknown_payees: bool,
    pub pending_count: u64,
    pub max_pending: u64,
    pub max_open_holds_per_agent: u32,
    pub max_daily_holds_per_agent: u32,
    pub hold_ttl_ns: U64,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigView {
    pub owner: AccountId,
    pub paused: bool,
    pub tokens: Vec<AccountId>,
    pub next_payment_id: U64,
    pub event_standard: String,
    pub event_version: String,
    pub deposit_caps: Vec<DepositCapView>,
}

#[near(contract_state)]
#[derive(PanicOnDefault)]
pub struct PolicyWallet {
    owner: AccountId,
    paused: bool,
    tokens: Vec<AccountId>,
    agents: LookupMap<AccountId, StoredAgent>,
    next_payment_id: u64,
    pending: LookupMap<u64, PendingPayment>,
    pending_order: Vec<u64>,
    approval_threshold: u128,
    review_unknown_payees: bool,
    caps: Vec<TokenCap>,
}

fn fail(err: PolicyError) -> ! {
    env::panic_str(&err.to_string())
}

fn fail_with(code: &str, description: &str) -> ! {
    env::panic_str(&format!("{code}: {description}"))
}

fn assert_initializer() {
    let me = env::current_account_id();
    let predecessor = env::predecessor_account_id();
    if predecessor == me {
        return;
    }
    let parent_ok = me
        .as_str()
        .split_once('.')
        .is_some_and(|(_, parent)| predecessor.as_str() == parent);
    if !parent_ok {
        fail_with(
            ERR_INIT_NOT_ALLOWED,
            "new may only be called by this account or its parent",
        );
    }
}

fn normalize_tokens(mut tokens: Vec<AccountId>) -> Vec<AccountId> {
    tokens.sort();
    tokens.dedup();
    if tokens.len() > MAX_TOKENS {
        fail_with(
            ERR_TOO_MANY_TOKENS,
            "at most 8 tokens; each token has its own limits",
        );
    }
    if tokens.contains(&env::current_account_id()) {
        fail_with(ERR_SELF_ACCOUNT, "the wallet cannot be its own token");
    }
    tokens
}

#[near]
impl PolicyWallet {
    #[init]
    pub fn new(owner: AccountId, tokens: Vec<AccountId>) -> Self {
        assert_initializer();
        if owner == env::current_account_id() {
            fail_with(ERR_SELF_ACCOUNT, "the wallet cannot own itself");
        }
        let tokens = normalize_tokens(tokens);
        let caps = initial_caps(&tokens);
        Self {
            owner,
            paused: false,
            tokens,
            agents: LookupMap::new(StorageKey::Agents),
            next_payment_id: 0,
            pending: LookupMap::new(StorageKey::Pending),
            pending_order: Vec::new(),
            approval_threshold: 0,
            review_unknown_payees: false,
            caps,
        }
    }

    // ----- agent method ---------------------------------------------------

    pub fn pay(
        &mut self,
        token: AccountId,
        receiver_id: AccountId,
        amount: U128,
        memo: Option<String>,
    ) -> PromiseOrValue<U64> {
        if !env::attached_deposit().is_zero() {
            fail_with(ERR_DEPOSIT_NOT_ZERO, "pay takes no deposit");
        }
        if memo.as_ref().is_some_and(|m| m.len() > MAX_MEMO_LEN) {
            fail_with(ERR_MEMO_TOO_LONG, "memo exceeds 256 bytes");
        }
        if self.paused {
            fail(PolicyError::Paused);
        }
        self.sweep_expired();
        let agent_id = env::predecessor_account_id();
        let gate = WalletGate {
            paused: self.paused,
            token_allowed: self.tokens.contains(&token),
        };
        let now = env::block_timestamp();
        let allowlisted = self
            .agents
            .get(&agent_id)
            .unwrap_or_else(|| fail(PolicyError::AgentInactive))
            .allows_payee(receiver_id.as_str());
        if !gate.token_allowed {
            fail(PolicyError::TokenNotAllowed);
        }
        let hold_new = self.review_unknown_payees && !allowlisted;
        let hold_amount =
            allowlisted && self.approval_threshold > 0 && amount.0 > self.approval_threshold;
        if hold_new || hold_amount {
            if receiver_id == env::current_account_id() {
                fail_with(ERR_SELF_ACCOUNT, "the wallet cannot be a payee");
            }
            if self.pending_order.len() >= MAX_PENDING {
                fail_with(
                    ERR_REVIEW_QUEUE_FULL,
                    "the owner still has payments waiting",
                );
            }
            let open_now = self.open_holds(&agent_id);
            let (policy, mut quota) = {
                let stored = self
                    .agents
                    .get(&agent_id)
                    .unwrap_or_else(|| fail(PolicyError::AgentInactive));
                let policy = load_policy(stored, &token).unwrap_or_else(|| {
                    fail_with(
                        ERR_TOKEN_LIMITS_UNSET,
                        "set a per-token limit before paying this token",
                    )
                });
                (policy, stored.hold_quota())
            };
            // Checked, not reserved. A later approve consumes the cap.
            if hold_new {
                policy
                    .check_unlisted(gate, amount.0, now)
                    .unwrap_or_else(|e| fail(e));
            } else {
                policy
                    .check(gate, receiver_id.as_str(), amount.0, now)
                    .unwrap_or_else(|e| fail(e));
            }
            if open_now >= MAX_OPEN_HOLDS_PER_AGENT as usize {
                fail(PolicyError::AgentOpenHolds);
            }
            quota.try_open(now).unwrap_or_else(|e| fail(e));
            let stored = self
                .agents
                .get_mut(&agent_id)
                .unwrap_or_else(|| fail(PolicyError::AgentInactive));
            stored.store_quota(quota);
            let payment_id = self.alloc_payment_id();
            let reason = if hold_new {
                REASON_NEW_PAYEE
            } else {
                REASON_ABOVE_THRESHOLD
            };
            self.pending.insert(
                payment_id,
                PendingPayment {
                    agent_id: agent_id.clone(),
                    token: token.clone(),
                    receiver_id: receiver_id.clone(),
                    amount: amount.0,
                    memo: memo.clone(),
                    reason: reason.to_string(),
                    window_index: window_index(now),
                    created_at_ns: now,
                },
            );
            self.pending_order.push(payment_id);
            WalletEvent::PaymentQueued {
                payment_id: U64(payment_id),
                agent_id,
                token,
                receiver_id,
                amount,
                reason: reason.to_string(),
            }
            .emit();
            return PromiseOrValue::Value(U64(payment_id));
        }

        if env::prepaid_gas() < GAS_MIN_PREPAID {
            fail_with(ERR_INSUFFICIENT_GAS, "attach at least 35 TGas");
        }
        let stored = self
            .agents
            .get_mut(&agent_id)
            .unwrap_or_else(|| fail(PolicyError::AgentInactive));
        let mut policy = load_policy(stored, &token).unwrap_or_else(|| {
            fail_with(
                ERR_TOKEN_LIMITS_UNSET,
                "set a per-token limit before paying this token",
            )
        });
        let reservation = policy
            .check_and_reserve(gate, receiver_id.as_str(), amount.0, now)
            .unwrap_or_else(|e| fail(e));
        write_spend(stored, &token, &policy);
        let payment_id = self.alloc_payment_id();
        PromiseOrValue::Promise(Self::schedule_transfer(ScheduledTransfer {
            agent_id,
            token,
            receiver_id,
            amount,
            memo,
            payment_id,
            window_index: reservation.window_index,
        }))
    }

    #[private]
    pub fn on_pay_complete(
        &mut self,
        agent_id: AccountId,
        token: AccountId,
        receiver_id: AccountId,
        amount: U128,
        payment_id: U64,
        window_index: U64,
    ) -> bool {
        if transfer_succeeded() {
            if let Some(cap) = self.caps.iter_mut().find(|c| c.token == token) {
                cap.custody = cap.custody.saturating_sub(amount.0);
            }
            WalletEvent::PaySettled {
                payment_id,
                agent_id,
                token,
                receiver_id,
                amount,
            }
            .emit();
            return true;
        }
        let release = match self.agents.get_mut(&agent_id) {
            Some(stored) => match load_policy(stored, &token) {
                Some(mut policy) => {
                    let reservation = Reservation {
                        amount: amount.0,
                        window_index: window_index.0,
                    };
                    match policy.release(reservation) {
                        Ok(ReleaseOutcome::Restored) => {
                            write_spend(stored, &token, &policy);
                            ReleaseStatus::Restored
                        }
                        Ok(ReleaseOutcome::WindowExpired) => ReleaseStatus::WindowExpired,
                        Err(_) => ReleaseStatus::Mismatch,
                    }
                }
                None => ReleaseStatus::Mismatch,
            },
            None => ReleaseStatus::Mismatch,
        };
        WalletEvent::PayFailed {
            payment_id,
            agent_id,
            token,
            receiver_id,
            amount,
            release,
        }
        .emit();
        false
    }

    // ----- owner methods (exactly 1 yoctoNEAR, predecessor == owner) ------

    #[payable]
    pub fn set_agent(
        &mut self,
        agent_id: AccountId,
        per_call_max: U128,
        daily_max: U128,
        payees: Vec<AccountId>,
    ) {
        self.assert_owner();
        let me = env::current_account_id();
        if agent_id == me || payees.contains(&me) {
            fail_with(ERR_SELF_ACCOUNT, "the wallet cannot be an agent or payee");
        }
        let mut payees = payees;
        payees.sort();
        payees.dedup();
        // Both branches refuse an oversized payee list (ToB C-ACB-2).
        if payees.len() > MAX_PAYEES {
            fail(PolicyError::InvalidPolicy);
        }
        let now = env::block_timestamp();
        let tokens = self.tokens.clone();
        let mut stored = self
            .agents
            .get(&agent_id)
            .cloned()
            .unwrap_or_else(empty_agent);
        stored.payees.clone_from(&payees);
        if let [token] = tokens.as_slice() {
            set_limits(
                &mut stored,
                &tokens,
                token,
                per_call_max.0,
                daily_max.0,
                now,
            )
            .unwrap_or_else(|e| fail(e));
        } else if per_call_max.0 != 0 || daily_max.0 != 0 {
            fail_with(ERR_AMBIGUOUS_LIMITS, "call set_token_limits once per token");
        }
        stored.active = true;
        self.agents.insert(agent_id.clone(), stored);
        WalletEvent::AgentSet {
            agent_id,
            per_call_max,
            daily_max,
            payees,
        }
        .emit();
    }

    #[payable]
    pub fn revoke_agent(&mut self, agent_id: AccountId) {
        self.assert_owner();
        let stored = self
            .agents
            .get_mut(&agent_id)
            .unwrap_or_else(|| fail(PolicyError::AgentInactive));
        stored.active = false;
        WalletEvent::AgentRevoked { agent_id }.emit();
    }

    #[payable]
    pub fn set_token_limits(
        &mut self,
        agent_id: AccountId,
        token: AccountId,
        per_call_max: U128,
        daily_max: U128,
    ) {
        self.assert_owner();
        if !self.tokens.contains(&token) {
            fail(PolicyError::TokenNotAllowed);
        }
        let now = env::block_timestamp();
        let tokens = self.tokens.clone();
        let stored = self
            .agents
            .get_mut(&agent_id)
            .unwrap_or_else(|| fail(PolicyError::AgentInactive));
        set_limits(stored, &tokens, &token, per_call_max.0, daily_max.0, now)
            .unwrap_or_else(|e| fail(e));
    }

    #[payable]
    pub fn set_tokens(&mut self, tokens: Vec<AccountId>) {
        self.assert_owner();
        let tokens = normalize_tokens(tokens);
        let mut caps = Vec::new();
        for token in &tokens {
            if let Some(existing) = self.caps.iter().find(|c| &c.token == token) {
                caps.push(existing.clone());
            } else if let Some(max_balance) = builtin_cap(token) {
                caps.push(TokenCap {
                    token: token.clone(),
                    max_balance,
                    custody: 0,
                });
            }
        }
        for old in &self.caps {
            if !tokens.contains(&old.token) && old.custody > 0 {
                caps.push(old.clone());
            }
        }
        self.tokens = tokens;
        self.caps = caps;
        WalletEvent::TokensSet {
            tokens: self.tokens.clone(),
        }
        .emit();
    }

    #[payable]
    pub fn set_deposit_cap(&mut self, token: AccountId, max_balance: U128) {
        self.assert_owner();
        if !self.tokens.contains(&token) {
            fail(PolicyError::TokenNotAllowed);
        }
        if let Some(hard) = builtin_cap(&token) {
            if max_balance.0 > hard {
                fail_with(ERR_BETA_CAP, "cannot raise the beta cap");
            }
        }
        if let Some(cap) = self.caps.iter_mut().find(|c| c.token == token) {
            cap.max_balance = max_balance.0;
        } else {
            self.caps.push(TokenCap {
                token,
                max_balance: max_balance.0,
                custody: 0,
            });
        }
    }

    #[payable]
    pub fn pause(&mut self) {
        self.assert_owner();
        self.paused = true;
        WalletEvent::Paused {
            by: self.owner.clone(),
        }
        .emit();
    }

    #[payable]
    pub fn unpause(&mut self) {
        self.assert_owner();
        self.paused = false;
        WalletEvent::Unpaused {
            by: self.owner.clone(),
        }
        .emit();
    }

    #[payable]
    pub fn set_review_policy(&mut self, approval_threshold: U128, review_unknown_payees: bool) {
        self.assert_owner();
        self.approval_threshold = approval_threshold.0;
        self.review_unknown_payees = review_unknown_payees;
    }

    #[payable]
    pub fn approve_payment(&mut self, payment_id: U64) -> Promise {
        self.assert_owner();
        if env::prepaid_gas() < GAS_MIN_PREPAID {
            fail_with(ERR_INSUFFICIENT_GAS, "attach at least 35 TGas");
        }
        if self.paused {
            fail(PolicyError::Paused);
        }
        self.sweep_expired();
        let pending =
            self.pending.get(&payment_id.0).cloned().unwrap_or_else(|| {
                fail_with(ERR_NOT_PENDING, "no payment is waiting with that id")
            });
        let now = env::block_timestamp();
        let gate = WalletGate {
            paused: self.paused,
            token_allowed: self.tokens.contains(&pending.token),
        };
        let reservation = {
            let stored = self
                .agents
                .get(&pending.agent_id)
                .unwrap_or_else(|| fail(PolicyError::AgentInactive));
            if !stored.active {
                fail(PolicyError::AgentInactive);
            }
            let mut policy = load_policy(stored, &pending.token).unwrap_or_else(|| {
                fail_with(
                    ERR_TOKEN_LIMITS_UNSET,
                    "set a per-token limit before approving this token",
                )
            });
            // The owner is authorizing the payee. Caps still apply.
            let reservation = policy
                .check_and_reserve_unlisted(gate, pending.amount, now)
                .unwrap_or_else(|e| fail(e));
            (policy, reservation)
        };
        let (policy, reservation) = reservation;
        let stored = self
            .agents
            .get_mut(&pending.agent_id)
            .unwrap_or_else(|| fail(PolicyError::AgentInactive));
        write_spend(stored, &pending.token, &policy);
        let mut quota = stored.hold_quota();
        quota.close_one();
        stored.store_quota(quota);
        self.take_pending(payment_id.0);
        Self::schedule_transfer(ScheduledTransfer {
            agent_id: pending.agent_id,
            token: pending.token,
            receiver_id: pending.receiver_id,
            amount: U128(pending.amount),
            memo: pending.memo,
            payment_id: payment_id.0,
            window_index: reservation.window_index,
        })
    }

    #[payable]
    pub fn reject_payment(&mut self, payment_id: U64) {
        self.assert_owner();
        self.sweep_expired();
        self.drop_hold(payment_id.0);
    }

    #[payable]
    pub fn reject_payments(&mut self, payment_ids: Vec<U64>) {
        self.assert_owner();
        if payment_ids.len() > MAX_PENDING {
            fail_with(ERR_REVIEW_QUEUE_FULL, "too many payment ids");
        }
        self.sweep_expired();
        let mut seen = Vec::new();
        for id in payment_ids {
            if seen.contains(&id.0) {
                continue;
            }
            seen.push(id.0);
            self.drop_hold(id.0);
        }
    }

    #[payable]
    pub fn reject_all(&mut self) -> U64 {
        self.assert_owner();
        self.sweep_expired();
        let ids = self.pending_order.clone();
        let n = ids.len() as u64;
        for id in ids {
            self.drop_hold(id);
        }
        U64(n)
    }

    pub fn expire_holds(&mut self) -> U64 {
        let before = self.pending_order.len();
        self.sweep_expired();
        U64((before - self.pending_order.len()) as u64)
    }

    #[payable]
    pub fn withdraw(&mut self, token: AccountId, amount: U128, to: AccountId) -> Promise {
        self.assert_owner();
        if amount.0 == 0 {
            fail(PolicyError::ZeroAmount);
        }
        if to == env::current_account_id() {
            fail_with(ERR_SELF_ACCOUNT, "cannot withdraw to the wallet itself");
        }
        if env::prepaid_gas() < GAS_MIN_PREPAID {
            fail_with(ERR_INSUFFICIENT_GAS, "attach at least 35 TGas");
        }
        ext_ft::ext(token.clone())
            .with_attached_deposit(ONE_YOCTO)
            .with_static_gas(GAS_FT_TRANSFER)
            .ft_transfer(to.clone(), amount, None)
            .then(
                Self::ext(env::current_account_id())
                    .with_static_gas(GAS_CALLBACK)
                    .on_withdraw_complete(token, amount, to),
            )
    }

    #[private]
    pub fn on_withdraw_complete(&mut self, token: AccountId, amount: U128, to: AccountId) -> bool {
        if transfer_succeeded() {
            if let Some(cap) = self.caps.iter_mut().find(|c| c.token == token) {
                cap.custody = cap.custody.saturating_sub(amount.0);
            }
            WalletEvent::Withdrawn { token, amount, to }.emit();
            true
        } else {
            WalletEvent::WithdrawFailed { token, amount, to }.emit();
            false
        }
    }

    // ----- close ------------------------------------------------------------

    #[payable]
    pub fn close(&mut self, beneficiary: AccountId) -> PromiseOrValue<bool> {
        self.assert_owner();
        if !self.paused {
            fail_with(ERR_NOT_PAUSED, "pause the wallet before closing");
        }
        let me = env::current_account_id();
        if beneficiary == me {
            fail_with(ERR_SELF_ACCOUNT, "the wallet cannot be its own beneficiary");
        }
        let tokens = self.tokens.clone();
        let Some((first, rest)) = tokens.split_first() else {
            // Nothing to check: close at once.
            WalletEvent::Closed {
                beneficiary: beneficiary.clone(),
            }
            .emit();
            return PromiseOrValue::Promise(Promise::new(me).delete_account(beneficiary));
        };
        let needed = GAS_BALANCE_QUERY
            .saturating_mul(tokens.len() as u64)
            .saturating_add(GAS_CLOSE_CALLBACK)
            .saturating_add(GAS_CLOSE_OVERHEAD);
        if env::prepaid_gas() < needed {
            fail_with(
                ERR_INSUFFICIENT_GAS,
                "attach 25 TGas plus 5 TGas per allowlisted token",
            );
        }
        let query = |token: &AccountId| {
            ext_ft::ext(token.clone())
                .with_static_gas(GAS_BALANCE_QUERY)
                .ft_balance_of(me.clone())
        };
        let balances = rest
            .iter()
            .fold(query(first), |all, token| all.and(query(token)));
        PromiseOrValue::Promise(
            balances.then(
                Self::ext(me.clone())
                    .with_static_gas(GAS_CLOSE_CALLBACK)
                    .on_close_check(beneficiary, tokens),
            ),
        )
    }

    #[private]
    pub fn on_close_check(
        &mut self,
        beneficiary: AccountId,
        tokens: Vec<AccountId>,
    ) -> PromiseOrValue<bool> {
        let held: Vec<TokenBalance> = tokens
            .into_iter()
            .enumerate()
            .filter_map(|(i, token)| {
                let balance = env::promise_result_checked(i as u64, MAX_BALANCE_RESULT_LEN)
                    .ok()
                    .and_then(|bytes| near_sdk::serde_json::from_slice::<U128>(&bytes).ok());
                match balance {
                    Some(U128(0)) => None,
                    other => Some(TokenBalance {
                        token,
                        balance: other,
                    }),
                }
            })
            .collect();
        if !held.is_empty() {
            WalletEvent::CloseRefused { tokens: held }.emit();
            return PromiseOrValue::Value(false);
        }
        WalletEvent::Closed {
            beneficiary: beneficiary.clone(),
        }
        .emit();
        PromiseOrValue::Promise(Promise::new(env::current_account_id()).delete_account(beneficiary))
    }

    // ----- funding ----------------------------------------------------------

    pub fn ft_on_transfer(
        &mut self,
        sender_id: AccountId,
        amount: U128,
        msg: String,
    ) -> PromiseOrValue<U128> {
        let _ = msg;
        let token = env::predecessor_account_id();
        if !self.tokens.contains(&token) {
            fail(PolicyError::TokenNotAllowed);
        }
        if let Some(cap) = self.caps.iter_mut().find(|c| c.token == token) {
            let next = cap
                .custody
                .checked_add(amount.0)
                .unwrap_or_else(|| fail_with(ERR_BETA_CAP, "beta deposit cap exceeded"));
            if next > cap.max_balance {
                fail_with(ERR_BETA_CAP, "beta deposit cap exceeded");
            }
            cap.custody = next;
        }
        WalletEvent::Funded {
            token,
            sender_id,
            amount,
        }
        .emit();
        PromiseOrValue::Value(U128(0))
    }

    // ----- views ------------------------------------------------------------

    pub fn get_agent(&self, agent_id: AccountId) -> Option<AgentView> {
        let now = env::block_timestamp();
        self.agents.get(&agent_id).map(|stored| {
            let budgets = self.budget_views(stored, now);
            // The top-level numbers describe the single allowlisted token;
            // they are zero when limits are per token.
            let single = self
                .single_budget(stored)
                .map(|b| budget_view(stored, b, now));
            let holds_today = holds_today(stored, now);
            AgentView {
                per_call_max: single.as_ref().map_or(U128(0), |v| v.per_call_max),
                daily_max: single.as_ref().map_or(U128(0), |v| v.daily_max),
                payees: stored.payees.clone(),
                active: stored.active,
                spent_in_window: single.as_ref().map_or(U128(0), |v| v.spent_in_window),
                remaining: single.as_ref().map_or(U128(0), |v| v.remaining),
                window_index: single
                    .as_ref()
                    .map_or(U64(window_index(now)), |v| v.window_index),
                resets_at_ns: U64(next_window_start(now)),
                budgets,
                open_holds: stored.holds_open,
                holds_today,
            }
        })
    }

    pub fn get_spent(&self, agent_id: AccountId) -> U128 {
        let now = env::block_timestamp();
        let Some(stored) = self.agents.get(&agent_id) else {
            return U128(0);
        };
        U128(self.single_budget(stored).map_or(0, |budget| {
            budget_view(stored, budget, now).spent_in_window.0
        }))
    }

    pub fn get_token_spent(&self, agent_id: AccountId, token: AccountId) -> U128 {
        let now = env::block_timestamp();
        let Some(stored) = self.agents.get(&agent_id) else {
            return U128(0);
        };
        U128(load_policy(stored, &token).map_or(0, |policy| policy.spent_at(now)))
    }

    pub fn get_pending(&self) -> Vec<PendingView> {
        self.pending_order
            .iter()
            .filter_map(|id| {
                self.pending.get(id).map(|pending| PendingView {
                    payment_id: U64(*id),
                    agent_id: pending.agent_id.clone(),
                    token: pending.token.clone(),
                    receiver_id: pending.receiver_id.clone(),
                    amount: U128(pending.amount),
                    memo: pending.memo.clone(),
                    reason: pending.reason.clone(),
                    window_index: U64(pending.window_index),
                    created_at_ns: U64(pending.created_at_ns),
                    expires_at_ns: U64(pending.created_at_ns.saturating_add(HOLD_TTL_NS)),
                })
            })
            .collect()
    }

    pub fn get_review_policy(&self) -> ReviewView {
        ReviewView {
            approval_threshold: U128(self.approval_threshold),
            review_unknown_payees: self.review_unknown_payees,
            pending_count: self.pending_order.len() as u64,
            max_pending: MAX_PENDING as u64,
            max_open_holds_per_agent: MAX_OPEN_HOLDS_PER_AGENT,
            max_daily_holds_per_agent: MAX_DAILY_HOLDS_PER_AGENT,
            hold_ttl_ns: U64(HOLD_TTL_NS),
        }
    }

    pub fn get_config(&self) -> ConfigView {
        ConfigView {
            owner: self.owner.clone(),
            paused: self.paused,
            tokens: self.tokens.clone(),
            next_payment_id: U64(self.next_payment_id),
            event_standard: events::EVENT_STANDARD.to_string(),
            event_version: events::EVENT_VERSION.to_string(),
            deposit_caps: self
                .caps
                .iter()
                .map(|cap| DepositCapView {
                    token: cap.token.clone(),
                    max_balance: U128(cap.max_balance),
                    custody: U128(cap.custody),
                })
                .collect(),
        }
    }
}

struct ScheduledTransfer {
    agent_id: AccountId,
    token: AccountId,
    receiver_id: AccountId,
    amount: U128,
    memo: Option<String>,
    payment_id: u64,
    window_index: u64,
}

impl PolicyWallet {
    fn alloc_payment_id(&mut self) -> u64 {
        let payment_id = self.next_payment_id;
        self.next_payment_id = payment_id
            .checked_add(1)
            .unwrap_or_else(|| fail(PolicyError::Overflow));
        payment_id
    }

    fn take_pending(&mut self, payment_id: u64) -> PendingPayment {
        let pending = self
            .pending
            .remove(&payment_id)
            .unwrap_or_else(|| fail_with(ERR_NOT_PENDING, "no payment is waiting with that id"));
        self.pending_order.retain(|id| *id != payment_id);
        pending
    }

    fn open_holds(&self, agent_id: &AccountId) -> usize {
        self.pending_order
            .iter()
            .filter(|id| {
                self.pending
                    .get(*id)
                    .is_some_and(|pending| &pending.agent_id == agent_id)
            })
            .count()
    }

    fn sweep_expired(&mut self) {
        let now = env::block_timestamp();
        let expired: Vec<u64> = self
            .pending_order
            .iter()
            .copied()
            .filter(|id| {
                self.pending
                    .get(id)
                    .is_some_and(|pending| now.saturating_sub(pending.created_at_ns) >= HOLD_TTL_NS)
            })
            .collect();
        for id in expired {
            let pending = self.take_pending(id);
            self.close_hold_slot(&pending.agent_id);
            WalletEvent::PaymentExpired {
                payment_id: U64(id),
                agent_id: pending.agent_id,
            }
            .emit();
        }
    }

    fn drop_hold(&mut self, payment_id: u64) {
        let pending = self.take_pending(payment_id);
        self.close_hold_slot(&pending.agent_id);
        WalletEvent::PaymentRejected {
            payment_id: U64(payment_id),
            agent_id: pending.agent_id,
            release: ReleaseStatus::Unreserved,
        }
        .emit();
    }

    fn close_hold_slot(&mut self, agent_id: &AccountId) {
        if let Some(stored) = self.agents.get_mut(agent_id) {
            let mut quota = stored.hold_quota();
            quota.close_one();
            stored.store_quota(quota);
        }
    }

    fn budget_views(&self, stored: &StoredAgent, now: u64) -> Vec<TokenBudgetView> {
        stored
            .budgets
            .iter()
            .filter(|budget| self.tokens.contains(&budget.token))
            .map(|budget| budget_view(stored, budget, now))
            .collect()
    }

    fn single_budget<'a>(&self, stored: &'a StoredAgent) -> Option<&'a TokenBudget> {
        match self.tokens.as_slice() {
            [token] => stored.budget(token),
            _ => None,
        }
    }

    fn schedule_transfer(transfer: ScheduledTransfer) -> Promise {
        let ScheduledTransfer {
            agent_id,
            token,
            receiver_id,
            amount,
            memo,
            payment_id,
            window_index,
        } = transfer;
        WalletEvent::PayRequested {
            payment_id: U64(payment_id),
            agent_id: agent_id.clone(),
            token: token.clone(),
            receiver_id: receiver_id.clone(),
            amount,
            window_index: U64(window_index),
        }
        .emit();
        ext_ft::ext(token.clone())
            .with_attached_deposit(ONE_YOCTO)
            .with_static_gas(GAS_FT_TRANSFER)
            .ft_transfer(receiver_id.clone(), amount, memo)
            .then(
                Self::ext(env::current_account_id())
                    .with_static_gas(GAS_CALLBACK)
                    .on_pay_complete(
                        agent_id,
                        token,
                        receiver_id,
                        amount,
                        U64(payment_id),
                        U64(window_index),
                    ),
            )
    }

    fn assert_owner(&self) {
        assert_one_yocto();
        if env::predecessor_account_id() != self.owner {
            fail_with(ERR_NOT_OWNER, "only the owner can call this method");
        }
    }
}

fn transfer_succeeded() -> bool {
    !matches!(env::promise_result_checked(0, 0), Err(PromiseError::Failed))
}

fn payee_names(payees: &[AccountId]) -> Vec<String> {
    payees.iter().map(ToString::to_string).collect()
}

fn empty_agent() -> StoredAgent {
    StoredAgent {
        payees: Vec::new(),
        active: true,
        holds_open: 0,
        holds_created: 0,
        holds_window: 0,
        budgets: Vec::new(),
    }
}

fn builtin_cap(token: &AccountId) -> Option<u128> {
    match token.as_str() {
        USDC_MAINNET => Some(BETA_USDC_CAP),
        WRAP_NEAR => Some(BETA_WNEAR_CAP),
        _ => None,
    }
}

fn initial_caps(tokens: &[AccountId]) -> Vec<TokenCap> {
    tokens
        .iter()
        .filter_map(|token| {
            builtin_cap(token).map(|max_balance| TokenCap {
                token: token.clone(),
                max_balance,
                custody: 0,
            })
        })
        .collect()
}

fn load_policy(stored: &StoredAgent, token: &AccountId) -> Option<AgentPolicy> {
    let budget = stored.budget(token)?;
    AgentPolicy::from_parts(
        budget.per_call_max,
        budget.daily_max,
        payee_names(&stored.payees),
        stored.active,
        budget.spent_in_window,
        budget.window_index,
    )
    .ok()
}

fn write_spend(stored: &mut StoredAgent, token: &AccountId, policy: &AgentPolicy) {
    stored.active = policy.active();
    if let Some(budget) = stored.budgets.iter_mut().find(|b| &b.token == token) {
        budget.spent_in_window = policy.spent_in_window();
        budget.window_index = policy.window_index();
    }
}

fn set_limits(
    stored: &mut StoredAgent,
    tokens: &[AccountId],
    token: &AccountId,
    per_call_max: u128,
    daily_max: u128,
    now: u64,
) -> Result<(), PolicyError> {
    // Validates per_call_max > 0, daily_max >= per_call_max and the payees.
    AgentPolicy::new(per_call_max, daily_max, payee_names(&stored.payees))?;
    if let Some(budget) = stored.budgets.iter_mut().find(|b| &b.token == token) {
        budget.per_call_max = per_call_max;
        budget.daily_max = daily_max;
        return Ok(());
    }
    let today = window_index(now);
    stored.budgets.retain(|b| {
        tokens.contains(&b.token) || (b.window_index >= today && b.spent_in_window > 0)
    });
    stored.budgets.push(TokenBudget {
        token: token.clone(),
        per_call_max,
        daily_max,
        spent_in_window: 0,
        window_index: 0,
    });
    Ok(())
}

fn holds_today(stored: &StoredAgent, now: u64) -> u32 {
    let window = window_index(now).max(stored.holds_window);
    if window > stored.holds_window {
        0
    } else {
        stored.holds_created
    }
}

fn budget_view(stored: &StoredAgent, budget: &TokenBudget, now: u64) -> TokenBudgetView {
    let policy = AgentPolicy::from_parts(
        budget.per_call_max,
        budget.daily_max,
        payee_names(&stored.payees),
        stored.active,
        budget.spent_in_window,
        budget.window_index,
    )
    .unwrap_or_else(|e| fail(e));
    TokenBudgetView {
        token: budget.token.clone(),
        per_call_max: U128(budget.per_call_max),
        daily_max: U128(budget.daily_max),
        spent_in_window: U128(policy.spent_at(now)),
        remaining: U128(policy.remaining_at(now)),
        window_index: U64(window_index(now).max(budget.window_index)),
    }
}
