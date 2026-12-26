use super::*;
use near_sdk::test_utils::{get_created_receipts, get_logs, VMContextBuilder};
use near_sdk::{testing_env, PromiseResult, RuntimeFeesConfig};
use policy_core::NANOS_PER_DAY;

const PER_CALL: u128 = 50_000; // 0.05 USDC at 6 decimals
const DAILY: u128 = 200_000; // 0.20 USDC
const T0: u64 = 20_758 * NANOS_PER_DAY + 3_600 * 1_000_000_000;
const DAY0: u64 = 20_758;

fn acc(s: &str) -> AccountId {
    s.parse().unwrap()
}
fn wallet() -> AccountId {
    acc("agent-wallet.owner.near")
}
fn owner() -> AccountId {
    acc("owner.near")
}
fn agent() -> AccountId {
    acc("agent.near")
}
fn gateway() -> AccountId {
    acc("gateway.near")
}
fn usdc() -> AccountId {
    acc("usdc.near")
}
fn dai() -> AccountId {
    acc("dai.near")
}

struct Ctx {
    predecessor: AccountId,
    deposit: u128,
    ts: u64,
    gas_tgas: u64,
}

impl Ctx {
    fn new(predecessor: AccountId) -> Self {
        Ctx {
            predecessor,
            deposit: 0,
            ts: T0,
            // Gas accumulates across calls inside one mocked context, and
            // each pay attaches 25 TGas statically; 300 TGas (the protocol
            // per-receipt maximum) leaves room for several pays per test.
            gas_tgas: 300,
        }
    }
    fn deposit(mut self, yocto: u128) -> Self {
        self.deposit = yocto;
        self
    }
    fn at(mut self, ts: u64) -> Self {
        self.ts = ts;
        self
    }
    fn gas(mut self, tgas: u64) -> Self {
        self.gas_tgas = tgas;
        self
    }
    fn build(&self) -> near_sdk::VMContext {
        VMContextBuilder::new()
            .current_account_id(wallet())
            .signer_account_id(self.predecessor.clone())
            .predecessor_account_id(self.predecessor.clone())
            .attached_deposit(NearToken::from_yoctonear(self.deposit))
            .block_timestamp(self.ts)
            .prepaid_gas(Gas::from_tgas(self.gas_tgas))
            .build()
    }
    fn set(self) {
        testing_env!(self.build());
    }
    fn set_with_result(self, result: PromiseResult) {
        self.set_with_results(vec![result]);
    }
    fn set_with_results(self, results: Vec<PromiseResult>) {
        testing_env!(
            self.build(),
            near_sdk::test_vm_config(),
            RuntimeFeesConfig::test(),
            std::collections::HashMap::default(),
            results
        );
    }
}

fn as_owner() -> Ctx {
    Ctx::new(owner()).deposit(1)
}
fn as_agent() -> Ctx {
    Ctx::new(agent())
}
fn as_self() -> Ctx {
    Ctx::new(wallet())
}

fn setup() -> PolicyWallet {
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc()]);
    as_owner().set();
    w.set_agent(agent(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    w
}

fn settle(result: PromiseOrValue<U64>) {
    if let PromiseOrValue::Promise(promise) = result {
        promise.detach();
    }
}

fn pay(w: &mut PolicyWallet, amount: u128) {
    settle(w.pay(usdc(), gateway(), U128(amount), None));
}

fn events() -> Vec<String> {
    get_logs()
        .into_iter()
        .filter_map(|l| l.strip_prefix("EVENT_JSON:").map(str::to_string))
        .collect()
}

fn event_names() -> Vec<String> {
    events()
        .iter()
        .map(|e| {
            let v: near_sdk::serde_json::Value = near_sdk::serde_json::from_str(e).unwrap();
            assert_eq!(v["standard"], "aps_policy_wallet");
            assert_eq!(v["version"], "1.0.0");
            v["event"].as_str().unwrap().to_string()
        })
        .collect()
}

// ----- new ------------------------------------------------------------------

#[test]
fn new_initializes_config() {
    as_self().set();
    // A repeated token is one token.
    let w = PolicyWallet::new(owner(), vec![usdc(), usdc()]);
    let c = w.get_config();
    assert_eq!(c.owner, owner());
    assert!(!c.paused);
    assert_eq!(c.tokens, vec![usdc()]);
    assert_eq!(c.next_payment_id, U64(0));
    assert_eq!(c.event_standard, "aps_policy_wallet");
    assert_eq!(c.event_version, "1.0.0");
}

#[test]
#[should_panic(expected = "ERR_INIT_NOT_ALLOWED")]
fn new_rejects_a_third_party() {
    Ctx::new(acc("mallory.near")).set();
    PolicyWallet::new(owner(), vec![usdc()]);
}

#[test]
fn new_accepts_the_parent_account() {
    // The wallet is `agent-wallet.owner.near`, so `owner.near` is its parent.
    Ctx::new(owner()).set();
    let w = PolicyWallet::new(acc("alice.near"), vec![usdc()]);
    assert_eq!(w.get_config().owner, acc("alice.near"));
}

#[test]
#[should_panic(expected = "ERR_SELF_ACCOUNT")]
fn new_rejects_wallet_as_owner() {
    as_self().set();
    PolicyWallet::new(wallet(), vec![usdc()]);
}

#[test]
#[should_panic(expected = "ERR_TOO_MANY_TOKENS")]
fn new_rejects_too_many_tokens() {
    as_self().set();
    let tokens = (0..=MAX_TOKENS)
        .map(|i| acc(&format!("t{i}.near")))
        .collect();
    PolicyWallet::new(owner(), tokens);
}

#[test]
fn limits_sized_for_one_token_cannot_move_another() {
    let wnear = acc("wrap.near");
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![wnear.clone(), usdc()]);
    as_owner().set();
    w.set_agent(agent(), U128(0), U128(0), vec![gateway()]);
    let per_call: u128 = 1_000_000_000_000_000_000_000; // 0.001 at 24 decimals
    let daily: u128 = 3_000_000_000_000_000_000_000; // 0.003 at 24 decimals
    w.set_token_limits(agent(), wnear.clone(), U128(per_call), U128(daily));
    w.set_token_limits(agent(), usdc(), U128(1_000), U128(1_000));
    as_agent().set();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), gateway(), U128(1_000_000_000_000_000), None));
    }));
    assert!(caught.is_err());
    assert_eq!(w.get_token_spent(agent(), usdc()), U128(0));
    assert_eq!(w.get_token_spent(agent(), wnear.clone()), U128(0));
    settle(w.pay(wnear.clone(), gateway(), U128(per_call), None));
    assert_eq!(w.get_token_spent(agent(), wnear), U128(per_call));
    assert_eq!(w.get_token_spent(agent(), usdc()), U128(0));
}

// ----- pay: happy path and events -------------------------------------------

#[test]
fn pay_reserves_schedules_transfer_and_emits() {
    let mut w = setup();
    as_agent().set();
    settle(w.pay(usdc(), gateway(), U128(PER_CALL), Some("job-1".into())));
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
    assert_eq!(w.get_config().next_payment_id, U64(1));
    assert_eq!(
        events(),
        vec![format!(
            r#"{{"standard":"aps_policy_wallet","version":"1.0.0","event":"pay_requested","data":{{"payment_id":"0","agent_id":"agent.near","token":"usdc.near","receiver_id":"gateway.near","amount":"50000","window_index":"{DAY0}"}}}}"#
        )]
    );
    // ft_transfer to the token, then the callback to the wallet itself.
    let receipts = get_created_receipts();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].receiver_id, usdc());
    assert_eq!(receipts[1].receiver_id, wallet());
    let (method, deposit, args) = function_call(&receipts[0]);
    assert_eq!((method.as_str(), deposit), ("ft_transfer", 1));
    assert_eq!(
        args,
        r#"{"receiver_id":"gateway.near","amount":"50000","memo":"job-1"}"#
    );
    let (method, deposit, _) = function_call(&receipts[1]);
    assert_eq!((method.as_str(), deposit), ("on_pay_complete", 0));
}

fn function_call(receipt: &near_sdk::mock::Receipt) -> (String, u128, String) {
    let calls: Vec<_> = receipt
        .actions
        .iter()
        .filter_map(|a| match a {
            near_sdk::mock::MockAction::FunctionCallWeight {
                method_name,
                args,
                attached_deposit,
                ..
            } => Some((
                String::from_utf8(method_name.clone()).unwrap(),
                attached_deposit.as_yoctonear(),
                String::from_utf8(args.clone()).unwrap(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "{:?}", receipt.actions);
    calls.into_iter().next().unwrap()
}

#[test]
fn two_pays_in_the_same_block_both_count() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, 30_000);
    pay(&mut w, 30_000);
    assert_eq!(w.get_spent(agent()), U128(60_000));
    assert_eq!(w.get_config().next_payment_id, U64(2));
}

// ----- pay: every refusal code ------------------------------------------------

#[test]
#[should_panic(expected = "ERR_PER_CALL_LIMIT")]
fn pay_over_per_call_limit() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, PER_CALL + 1);
}

#[test]
#[should_panic(expected = "ERR_DAILY_LIMIT")]
fn pay_over_daily_limit() {
    let mut w = setup();
    as_agent().set();
    for _ in 0..4 {
        pay(&mut w, PER_CALL);
    }
    assert_eq!(w.get_agent(agent()).unwrap().remaining, U128(0));
    pay(&mut w, 1);
}

#[test]
#[should_panic(expected = "ERR_PAYEE_NOT_ALLOWED")]
fn pay_to_non_allowlisted_payee() {
    let mut w = setup();
    as_agent().set();
    settle(w.pay(usdc(), acc("attacker.near"), U128(1), None));
}

#[test]
#[should_panic(expected = "ERR_TOKEN_NOT_ALLOWED")]
fn pay_with_disallowed_token() {
    let mut w = setup();
    as_agent().set();
    settle(w.pay(dai(), gateway(), U128(1), None));
}

#[test]
#[should_panic(expected = "ERR_PAUSED")]
fn pay_while_paused() {
    let mut w = setup();
    as_owner().set();
    w.pause();
    as_agent().set();
    pay(&mut w, 1);
}

#[test]
#[should_panic(expected = "ERR_AGENT_INACTIVE")]
fn pay_by_unknown_agent() {
    let mut w = setup();
    Ctx::new(acc("stranger.near")).set();
    pay(&mut w, 1);
}

#[test]
#[should_panic(expected = "ERR_AGENT_INACTIVE")]
fn pay_by_revoked_agent() {
    let mut w = setup();
    as_owner().set();
    w.revoke_agent(agent());
    as_agent().set();
    pay(&mut w, 1);
}

#[test]
#[should_panic(expected = "ERR_ZERO_AMOUNT")]
fn pay_zero_amount() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, 0);
}

#[test]
#[should_panic(expected = "ERR_DEPOSIT_NOT_ZERO")]
fn pay_with_deposit() {
    let mut w = setup();
    as_agent().deposit(1).set();
    pay(&mut w, 1);
}

#[test]
#[should_panic(expected = "ERR_MEMO_TOO_LONG")]
fn pay_with_long_memo() {
    let mut w = setup();
    as_agent().set();
    settle(w.pay(
        usdc(),
        gateway(),
        U128(1),
        Some("m".repeat(MAX_MEMO_LEN + 1)),
    ));
}

#[test]
#[should_panic(expected = "ERR_INSUFFICIENT_GAS")]
fn pay_with_too_little_gas() {
    let mut w = setup();
    as_agent().gas(30).set();
    pay(&mut w, 1);
}

#[test]
#[should_panic(expected = "ERR_OVERFLOW")]
fn pay_overflow_adjacent_amount() {
    let mut w = setup();
    as_owner().set();
    w.set_agent(agent(), U128(u128::MAX), U128(u128::MAX), vec![gateway()]);
    as_agent().set();
    pay(&mut w, u128::MAX - 1);
    assert_eq!(w.get_spent(agent()), U128(u128::MAX - 1));
    pay(&mut w, 2);
}

// ----- window rollover --------------------------------------------------------

#[test]
fn window_rolls_over_at_utc_midnight() {
    let mut w = setup();
    as_agent().set();
    for _ in 0..4 {
        pay(&mut w, PER_CALL);
    }
    let midnight = (DAY0 + 1) * NANOS_PER_DAY;
    as_agent().at(midnight - 1).set();
    assert_eq!(w.get_agent(agent()).unwrap().remaining, U128(0));
    as_agent().at(midnight).set();
    let view = w.get_agent(agent()).unwrap();
    assert_eq!(view.spent_in_window, U128(0));
    assert_eq!(view.window_index, U64(DAY0 + 1));
    assert_eq!(view.resets_at_ns, U64(midnight + NANOS_PER_DAY));
    pay(&mut w, PER_CALL);
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
}

// ----- on_pay_complete ----------------------------------------------------------

fn complete(
    w: &mut PolicyWallet,
    result: PromiseResult,
    amount: u128,
    window: u64,
    ts: u64,
) -> bool {
    as_self().at(ts).set_with_result(result);
    w.on_pay_complete(
        agent(),
        usdc(),
        gateway(),
        U128(amount),
        U64(0),
        U64(window),
    )
}

#[test]
fn callback_success_keeps_spend_and_emits_settled() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, PER_CALL);
    assert!(complete(
        &mut w,
        PromiseResult::Successful(vec![]),
        PER_CALL,
        DAY0,
        T0
    ));
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
    assert_eq!(event_names(), vec!["pay_settled"]);
}

#[test]
fn callback_success_with_a_return_value_keeps_the_spend() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, PER_CALL);
    assert!(complete(
        &mut w,
        PromiseResult::Successful(b"true".to_vec()),
        PER_CALL,
        DAY0,
        T0
    ));
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
    assert_eq!(event_names(), vec!["pay_settled"]);
}

#[test]
fn callback_failure_releases_the_reservation() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, 20_000);
    pay(&mut w, PER_CALL);
    assert!(!complete(&mut w, PromiseResult::Failed, PER_CALL, DAY0, T0));
    assert_eq!(w.get_spent(agent()), U128(20_000));
    let logged = events();
    assert_eq!(logged.len(), 1);
    assert!(logged[0].contains(r#""event":"pay_failed""#));
    assert!(logged[0].contains(r#""release":"restored""#));
}

#[test]
fn callback_failure_after_rollover_does_not_touch_new_window() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, PER_CALL);
    let next_day = (DAY0 + 1) * NANOS_PER_DAY + 10;
    as_agent().at(next_day).set();
    pay(&mut w, 10_000);
    assert!(!complete(
        &mut w,
        PromiseResult::Failed,
        PER_CALL,
        DAY0,
        next_day
    ));
    let logged = events();
    assert_eq!(logged.len(), 1);
    assert!(logged[0].contains(r#""event":"pay_failed""#));
    assert!(logged[0].contains(r#""release":"window_expired""#));
    as_agent().at(next_day).set();
    assert_eq!(w.get_spent(agent()), U128(10_000));
}

#[test]
fn callback_failure_for_revoked_agent_still_releases() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, PER_CALL);
    as_owner().set();
    w.revoke_agent(agent());
    assert!(!complete(&mut w, PromiseResult::Failed, PER_CALL, DAY0, T0));
    let view = w.get_agent(agent()).unwrap();
    assert!(!view.active);
    assert_eq!(view.spent_in_window, U128(0));
}

#[test]
fn callback_failure_without_reservation_reports_mismatch() {
    let mut w = setup();
    assert!(!complete(&mut w, PromiseResult::Failed, 1, DAY0, T0));
    assert_eq!(w.get_spent(agent()), U128(0));
    assert!(events()[0].contains(r#""release":"mismatch""#));
}

// ----- owner methods: the agent can never reach them -------------------------

macro_rules! agent_cannot_call {
    ($name:ident, $deposit:expr, $expected:literal, |$w:ident| $call:expr) => {
        #[test]
        #[should_panic(expected = $expected)]
        fn $name() {
            let mut $w = setup();
            as_agent().deposit($deposit).set();
            $call;
        }
    };
}

// The near-sdk `assert_one_yocto` message is
// "Requires attached deposit of exactly 1 yoctoNEAR".

// Zero deposit: what a function-call access key is limited to.
agent_cannot_call!(fc_key_cannot_set_agent, 0, "exactly 1 yoctoNEAR", |w| w
    .set_agent(
        agent(),
        U128(u128::MAX),
        U128(u128::MAX),
        vec![acc("attacker.near")]
    ));
agent_cannot_call!(fc_key_cannot_revoke_agent, 0, "exactly 1 yoctoNEAR", |w| w
    .revoke_agent(agent()));
agent_cannot_call!(fc_key_cannot_set_tokens, 0, "exactly 1 yoctoNEAR", |w| w
    .set_tokens(vec![dai()]));
agent_cannot_call!(fc_key_cannot_pause, 0, "exactly 1 yoctoNEAR", |w| w.pause());
agent_cannot_call!(fc_key_cannot_unpause, 0, "exactly 1 yoctoNEAR", |w| w
    .unpause());
agent_cannot_call!(fc_key_cannot_withdraw, 0, "exactly 1 yoctoNEAR", |w| w
    .withdraw(usdc(), U128(1), agent())
    .detach());
// One yocto attached (a full-access key on the agent account): the
// predecessor check refuses.
agent_cannot_call!(agent_full_key_cannot_set_agent, 1, "ERR_NOT_OWNER", |w| w
    .set_agent(agent(), U128(1), U128(1), vec![]));
agent_cannot_call!(agent_full_key_cannot_withdraw, 1, "ERR_NOT_OWNER", |w| w
    .withdraw(usdc(), U128(1), agent())
    .detach());
agent_cannot_call!(fc_key_cannot_set_review, 0, "exactly 1 yoctoNEAR", |w| w
    .set_review_policy(U128(1), true));
agent_cannot_call!(fc_key_cannot_approve, 0, "exactly 1 yoctoNEAR", |w| w
    .approve_payment(U64(0))
    .detach());
agent_cannot_call!(fc_key_cannot_reject, 0, "exactly 1 yoctoNEAR", |w| w
    .reject_payment(U64(0)));
agent_cannot_call!(fc_key_cannot_reject_all, 0, "exactly 1 yoctoNEAR", |w| w
    .reject_all());
agent_cannot_call!(
    fc_key_cannot_reject_payments,
    0,
    "exactly 1 yoctoNEAR",
    |w| w.reject_payments(vec![U64(0)])
);
agent_cannot_call!(
    fc_key_cannot_set_token_limits,
    0,
    "exactly 1 yoctoNEAR",
    |w| w.set_token_limits(agent(), usdc(), U128(1), U128(1))
);
agent_cannot_call!(
    fc_key_cannot_set_deposit_cap,
    0,
    "exactly 1 yoctoNEAR",
    |w| w.set_deposit_cap(usdc(), U128(1))
);
agent_cannot_call!(agent_cannot_reject_all, 1, "ERR_NOT_OWNER", |w| w
    .reject_all());
agent_cannot_call!(agent_cannot_set_token_limits, 1, "ERR_NOT_OWNER", |w| w
    .set_token_limits(agent(), usdc(), U128(1), U128(1)));
agent_cannot_call!(fc_key_cannot_close, 0, "exactly 1 yoctoNEAR", |w| w
    .close(agent())
    .detach());
agent_cannot_call!(agent_full_key_cannot_close, 1, "ERR_NOT_OWNER", |w| w
    .close(agent())
    .detach());

#[test]
#[should_panic(expected = "Requires attached deposit of exactly 1 yoctoNEAR")]
fn owner_with_two_yocto_is_refused() {
    let mut w = setup();
    Ctx::new(owner()).deposit(2).set();
    w.pause();
}

// ----- set_agent / revoke_agent -----------------------------------------------

#[test]
fn set_agent_emits_and_normalizes_payees() {
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc()]);
    as_owner().set();
    w.set_agent(
        agent(),
        U128(PER_CALL),
        U128(DAILY),
        vec![gateway(), acc("b.near"), gateway()],
    );
    let view = w.get_agent(agent()).unwrap();
    assert_eq!(view.payees, vec![acc("b.near"), gateway()]);
    assert!(view.active);
    assert_eq!(
        events(),
        vec![
            r#"{"standard":"aps_policy_wallet","version":"1.0.0","event":"agent_set","data":{"agent_id":"agent.near","per_call_max":"50000","daily_max":"200000","payees":["b.near","gateway.near"]}}"#
        ]
    );
}

#[test]
fn set_agent_reconfigure_keeps_the_window() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, PER_CALL);
    as_owner().set();
    w.revoke_agent(agent());
    w.set_agent(agent(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    let view = w.get_agent(agent()).unwrap();
    assert!(view.active);
    assert_eq!(view.spent_in_window, U128(PER_CALL));
}

#[test]
#[should_panic(expected = "ERR_INVALID_POLICY")]
fn set_agent_rejects_zero_per_call() {
    let mut w = setup();
    as_owner().set();
    w.set_agent(agent(), U128(0), U128(DAILY), vec![gateway()]);
}

#[test]
#[should_panic(expected = "ERR_INVALID_POLICY")]
fn set_agent_rejects_daily_below_per_call() {
    let mut w = setup();
    as_owner().set();
    w.set_agent(agent(), U128(DAILY + 1), U128(DAILY), vec![gateway()]);
}

#[test]
#[should_panic(expected = "ERR_INVALID_POLICY")]
fn set_agent_rejects_too_many_payees() {
    let mut w = setup();
    as_owner().set();
    let payees = (0..=policy_core::MAX_PAYEES)
        .map(|i| acc(&format!("p{i}.near")))
        .collect();
    w.set_agent(agent(), U128(1), U128(1), payees);
}

#[test]
#[should_panic(expected = "ERR_SELF_ACCOUNT")]
fn set_agent_rejects_wallet_as_payee() {
    let mut w = setup();
    as_owner().set();
    w.set_agent(agent(), U128(1), U128(1), vec![wallet()]);
}

#[test]
fn revoke_agent_emits_and_deactivates() {
    let mut w = setup();
    as_owner().set();
    w.revoke_agent(agent());
    assert!(!w.get_agent(agent()).unwrap().active);
    assert_eq!(event_names(), vec!["agent_revoked"]);
}

#[test]
#[should_panic(expected = "ERR_AGENT_INACTIVE")]
fn revoke_unknown_agent() {
    let mut w = setup();
    as_owner().set();
    w.revoke_agent(acc("stranger.near"));
}

// ----- set_tokens / pause / unpause -------------------------------------------

#[test]
fn set_tokens_replaces_the_allowlist() {
    let mut w = setup();
    as_owner().set();
    w.set_tokens(vec![dai()]);
    assert_eq!(w.get_config().tokens, vec![dai()]);
    assert_eq!(event_names(), vec!["tokens_set"]);
}

#[test]
#[should_panic(expected = "ERR_TOKEN_NOT_ALLOWED")]
fn removed_token_is_refused() {
    let mut w = setup();
    as_owner().set();
    w.set_tokens(vec![dai()]);
    as_agent().set();
    pay(&mut w, 1);
}

#[test]
fn pause_and_unpause_toggle_and_emit() {
    let mut w = setup();
    as_owner().set();
    w.pause();
    assert!(w.get_config().paused);
    w.unpause();
    assert!(!w.get_config().paused);
    assert_eq!(event_names(), vec!["paused", "unpaused"]);
    as_agent().set();
    pay(&mut w, 1);
    assert_eq!(w.get_spent(agent()), U128(1));
}

// ----- withdraw -------------------------------------------------------------------

#[test]
fn withdraw_schedules_transfer_and_callback() {
    let mut w = setup();
    as_owner().set();
    w.pause();
    w.withdraw(dai(), U128(123), owner()).detach();
    let receipts = get_created_receipts();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].receiver_id, dai());
    let (method, deposit, args) = function_call(&receipts[0]);
    assert_eq!((method.as_str(), deposit), ("ft_transfer", 1));
    assert_eq!(
        args,
        r#"{"receiver_id":"owner.near","amount":"123","memo":null}"#
    );
    let (method, _, _) = function_call(&receipts[1]);
    assert_eq!(method, "on_withdraw_complete");
}

#[test]
#[should_panic(expected = "ERR_ZERO_AMOUNT")]
fn withdraw_zero_is_refused() {
    let mut w = setup();
    as_owner().set();
    w.withdraw(usdc(), U128(0), owner()).detach();
}

#[test]
#[should_panic(expected = "ERR_SELF_ACCOUNT")]
fn withdraw_to_self_is_refused() {
    let mut w = setup();
    as_owner().set();
    w.withdraw(usdc(), U128(1), wallet()).detach();
}

#[test]
fn withdraw_callback_reports_both_outcomes() {
    let mut w = setup();
    as_self().set_with_result(PromiseResult::Successful(vec![]));
    assert!(w.on_withdraw_complete(usdc(), U128(5), owner()));
    assert_eq!(event_names(), vec!["withdrawn"]);
    as_self().set_with_result(PromiseResult::Failed);
    assert!(!w.on_withdraw_complete(usdc(), U128(5), owner()));
    assert_eq!(event_names(), vec!["withdraw_failed"]);
}

// ----- ft_on_transfer ---------------------------------------------------------------

#[test]
fn ft_on_transfer_accepts_allowlisted_token() {
    let mut w = setup();
    Ctx::new(usdc()).set();
    match w.ft_on_transfer(owner(), U128(1_000_000), String::new()) {
        PromiseOrValue::Value(unused) => assert_eq!(unused, U128(0)),
        PromiseOrValue::Promise(_) => panic!("expected a value"),
    }
    assert_eq!(event_names(), vec!["funded"]);
}

#[test]
#[should_panic(expected = "ERR_TOKEN_NOT_ALLOWED")]
fn ft_on_transfer_refuses_other_tokens() {
    let mut w = setup();
    Ctx::new(dai()).set();
    let _ = w.ft_on_transfer(owner(), U128(1), String::new());
}

// ----- close ----------------------------------------------------------------------------

fn paused_wallet() -> PolicyWallet {
    let mut w = setup();
    as_owner().set();
    w.pause();
    w
}

fn delete_beneficiaries() -> Vec<AccountId> {
    get_created_receipts()
        .iter()
        .flat_map(|r| r.actions.iter())
        .filter_map(|a| match a {
            near_sdk::mock::MockAction::DeleteAccount { beneficiary_id, .. } => {
                Some(beneficiary_id.clone())
            }
            _ => None,
        })
        .collect()
}

fn balance(b: u128) -> PromiseResult {
    PromiseResult::Successful(format!("\"{b}\"").into_bytes())
}

fn close_check(w: &mut PolicyWallet, results: Vec<PromiseResult>) -> Option<bool> {
    as_self().set_with_results(results);
    match w.on_close_check(owner(), vec![usdc()]) {
        PromiseOrValue::Value(v) => Some(v),
        PromiseOrValue::Promise(p) => {
            p.detach();
            None
        }
    }
}

#[test]
#[should_panic(expected = "exactly 1 yoctoNEAR")]
fn close_requires_one_yocto_from_owner() {
    let mut w = paused_wallet();
    Ctx::new(owner()).set();
    w.close(owner()).detach();
}

#[test]
#[should_panic(expected = "ERR_NOT_PAUSED")]
fn close_requires_paused() {
    let mut w = setup();
    as_owner().set();
    w.close(owner()).detach();
}

#[test]
#[should_panic(expected = "ERR_SELF_ACCOUNT")]
fn close_rejects_wallet_as_beneficiary() {
    let mut w = paused_wallet();
    as_owner().set();
    w.close(wallet()).detach();
}

#[test]
#[should_panic(expected = "ERR_INSUFFICIENT_GAS")]
fn close_requires_gas_for_the_query_and_the_callback() {
    // 5 TGas for the balance query, 15 for the callback, 10 of headroom.
    let mut w = paused_wallet();
    as_owner().gas(29).set();
    w.close(owner()).detach();
}

#[test]
fn close_queries_the_allowlisted_token_then_checks() {
    let mut w = paused_wallet();
    as_owner().set();
    w.close(owner()).detach();
    let receipts = get_created_receipts();
    let calls: Vec<(AccountId, String)> = receipts
        .iter()
        .map(|r| (r.receiver_id.clone(), function_call(r).0))
        .collect();
    assert_eq!(
        calls,
        vec![
            (usdc(), "ft_balance_of".to_string()),
            (wallet(), "on_close_check".to_string()),
        ]
    );
    let (_, deposit, args) = function_call(&receipts[0]);
    assert_eq!(deposit, 0);
    assert_eq!(args, r#"{"account_id":"agent-wallet.owner.near"}"#);
    assert!(delete_beneficiaries().is_empty());
}

#[test]
fn close_check_with_all_zero_balances_deletes_the_account() {
    let mut w = paused_wallet();
    assert_eq!(close_check(&mut w, vec![balance(0)]), None);
    assert_eq!(event_names(), vec!["closed"]);
    assert_eq!(
        events()[0],
        r#"{"standard":"aps_policy_wallet","version":"1.0.0","event":"closed","data":{"beneficiary":"owner.near"}}"#
    );
    assert_eq!(delete_beneficiaries(), vec![owner()]);
}

#[test]
fn close_check_with_a_nonzero_balance_refuses() {
    let mut w = paused_wallet();
    assert_eq!(close_check(&mut w, vec![balance(7)]), Some(false));
    assert_eq!(
        events(),
        vec![
            r#"{"standard":"aps_policy_wallet","version":"1.0.0","event":"close_refused","data":{"tokens":[{"token":"usdc.near","balance":"7"}]}}"#
        ]
    );
    assert!(delete_beneficiaries().is_empty());
    assert!(w.get_config().paused);
}

#[test]
fn close_check_with_a_failed_query_refuses() {
    let mut w = paused_wallet();
    assert_eq!(
        close_check(&mut w, vec![PromiseResult::Failed]),
        Some(false)
    );
    assert!(events()[0].contains(r#"{"token":"usdc.near","balance":null}"#));
    assert!(delete_beneficiaries().is_empty());
}

#[test]
fn close_check_with_an_unreadable_balance_refuses() {
    let mut w = paused_wallet();
    let garbage = PromiseResult::Successful(b"\"not a number\"".to_vec());
    assert_eq!(close_check(&mut w, vec![garbage]), Some(false));
    assert_eq!(event_names(), vec!["close_refused"]);
    assert!(delete_beneficiaries().is_empty());
}

#[test]
fn close_with_no_tokens_deletes_at_once() {
    let mut w = setup();
    as_owner().set();
    w.set_tokens(vec![]);
    w.pause();
    match w.close(owner()) {
        PromiseOrValue::Promise(p) => p.detach(),
        PromiseOrValue::Value(_) => panic!("expected the delete promise"),
    }
    assert_eq!(event_names(), vec!["tokens_set", "paused", "closed"]);
    assert_eq!(delete_beneficiaries(), vec![owner()]);
}

// ----- views --------------------------------------------------------------------------

#[test]
fn views_for_unknown_agent() {
    let w = setup();
    as_agent().set();
    assert_eq!(w.get_agent(acc("stranger.near")), None);
    assert_eq!(w.get_spent(acc("stranger.near")), U128(0));
    let review = w.get_review_policy();
    assert_eq!(review.approval_threshold, U128(0));
    assert!(!review.review_unknown_payees);
    assert!(w.get_pending().is_empty());
}

fn enable_review(w: &mut PolicyWallet, threshold: u128) {
    as_owner().set();
    w.set_review_policy(U128(threshold), true);
}

#[test]
fn review_defaults_off_and_an_unknown_payee_is_still_refused() {
    let mut w = setup();
    as_agent().set();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), acc("stranger.near"), U128(1), None));
    }));
    assert!(caught.is_err());
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
fn unknown_payee_is_queued_when_review_is_on_and_counts_against_the_day() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    let stranger = acc("stranger.near");
    match w.pay(usdc(), stranger.clone(), U128(1_000), Some("hold".into())) {
        PromiseOrValue::Value(U64(id)) => assert_eq!(id, 0),
        PromiseOrValue::Promise(_) => panic!("a new payee must wait, not transfer"),
    }
    assert!(get_created_receipts().is_empty());
    let pending = w.get_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].reason, REASON_NEW_PAYEE);
    assert_eq!(pending[0].receiver_id, stranger);
    assert_eq!(pending[0].memo.as_deref(), Some("hold"));
    assert_eq!(w.get_spent(agent()), U128(0));
    assert!(events()[0].contains(r#""event":"payment_queued""#));
    assert!(events()[0].contains(r#""reason":"new_payee""#));
}

#[test]
fn allowlisted_amount_above_the_threshold_waits_for_the_owner() {
    let mut w = setup();
    enable_review(&mut w, 1_000);
    as_agent().set();
    // At the threshold the payment still settles.
    settle(w.pay(usdc(), gateway(), U128(1_000), None));
    assert!(w.get_pending().is_empty());
    match w.pay(usdc(), gateway(), U128(1_001), None) {
        PromiseOrValue::Value(U64(id)) => assert_eq!(id, 1),
        PromiseOrValue::Promise(_) => panic!("above the threshold must wait"),
    }
    assert_eq!(w.get_pending()[0].reason, REASON_ABOVE_THRESHOLD);
    // The settled 1_000 counts. The hold of 1_001 does not.
    assert_eq!(w.get_spent(agent()), U128(1_000));
}

#[test]
fn queued_payment_still_obeys_the_per_call_and_daily_limits() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), acc("stranger.near"), U128(PER_CALL + 1), None));
    }));
    assert!(caught.is_err());
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
fn owner_rejects_a_queued_payment_and_restores_the_budget() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(4_000), None));
    as_owner().set();
    w.reject_payment(U64(0));
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(0));
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""event":"payment_rejected""#)
            && event.contains(r#""release":"unreserved""#)));
}

#[test]
fn owner_approves_a_queued_payment_and_schedules_the_transfer() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(
        usdc(),
        acc("stranger.near"),
        U128(4_000),
        Some("later".into()),
    ));
    as_owner().set();
    w.approve_payment(U64(0)).detach();
    assert!(w.get_pending().is_empty());
    // The reservation stays until the transfer callback.
    assert_eq!(w.get_spent(agent()), U128(4_000));
    let receipts = get_created_receipts();
    assert_eq!(receipts.len(), 2);
    let (method, deposit, args) = function_call(&receipts[0]);
    assert_eq!((method.as_str(), deposit), ("ft_transfer", 1));
    assert_eq!(
        args,
        r#"{"receiver_id":"stranger.near","amount":"4000","memo":"later"}"#
    );
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""event":"pay_requested""#)));
}

#[test]
#[should_panic(expected = "ERR_NOT_PENDING")]
fn approve_missing_payment_panics() {
    let mut w = setup();
    as_owner().set();
    w.approve_payment(U64(9)).detach();
}

#[test]
fn approve_refuses_a_revoked_agent_and_keeps_the_queue() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(10), None));
    as_owner().set();
    w.revoke_agent(agent());
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        w.approve_payment(U64(0)).detach();
    }));
    assert!(caught.is_err());
    assert_eq!(w.get_pending().len(), 1);
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
fn reject_still_works_after_revoke() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(10), None));
    as_owner().set();
    w.revoke_agent(agent());
    w.reject_payment(U64(0));
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
fn one_agent_cannot_fill_the_review_queue() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    for index in 0..policy_core::MAX_OPEN_HOLDS_PER_AGENT as usize {
        let payee = acc(&format!("p{index}.near"));
        settle(w.pay(usdc(), payee, U128(1), None));
    }
    assert_eq!(
        w.get_pending().len(),
        policy_core::MAX_OPEN_HOLDS_PER_AGENT as usize
    );
    assert_eq!(w.get_spent(agent()), U128(0));
    // The whole daily budget is still available to a real payee.
    settle(w.pay(usdc(), gateway(), U128(PER_CALL), None));
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), acc("overflow.near"), U128(1), None));
    }));
    assert!(caught.is_err());
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
}

#[test]
fn approve_rechecks_the_daily_cap_and_a_hold_does_not_block_it() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(PER_CALL), None));
    assert_eq!(w.get_spent(agent()), U128(0));
    for _ in 0..4 {
        settle(w.pay(usdc(), gateway(), U128(PER_CALL), None));
    }
    assert_eq!(w.get_spent(agent()), U128(DAILY));
    as_owner().set();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        w.approve_payment(U64(0)).detach();
    }));
    assert!(caught.is_err());
    assert_eq!(w.get_pending().len(), 1);
    assert_eq!(w.get_spent(agent()), U128(DAILY));
}

#[test]
fn approve_reserves_the_hold_and_reject_all_clears_the_rest() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("a.near"), U128(1_000), None));
    settle(w.pay(usdc(), acc("b.near"), U128(2_000), None));
    assert_eq!(w.get_spent(agent()), U128(0));
    as_owner().set();
    w.approve_payment(U64(0)).detach();
    assert_eq!(w.get_spent(agent()), U128(1_000));
    assert_eq!(w.get_pending().len(), 1);
    assert_eq!(w.reject_all(), U64(1));
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(1_000));
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""release":"unreserved""#)));
}

#[test]
fn reject_payments_drops_only_the_named_holds() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("a.near"), U128(1), None));
    settle(w.pay(usdc(), acc("b.near"), U128(1), None));
    as_owner().set();
    w.reject_payments(vec![U64(0)]);
    let pending = w.get_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].payment_id, U64(1));
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
#[should_panic(expected = "ERR_NOT_PENDING")]
fn reject_payments_refuses_an_unknown_id() {
    let mut w = setup();
    as_owner().set();
    w.reject_payments(vec![U64(9)]);
}

#[test]
#[should_panic(expected = "ERR_REVIEW_QUEUE_FULL")]
fn reject_payments_refuses_too_many_ids() {
    let mut w = setup();
    as_owner().set();
    let ids = (0..=MAX_PENDING as u64).map(U64).collect();
    w.reject_payments(ids);
}

#[test]
fn the_daily_hold_quota_survives_rejection_and_resets_next_day() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    for round in 0..2 {
        for index in 0..policy_core::MAX_OPEN_HOLDS_PER_AGENT as usize {
            let payee = acc(&format!("r{round}-{index}.near"));
            settle(w.pay(usdc(), payee, U128(1), None));
        }
        as_owner().set();
        w.reject_all();
        as_agent().set();
    }
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), acc("over.near"), U128(1), None));
    }));
    assert!(caught.is_err());
    assert!(w.get_pending().is_empty());
    let next = (DAY0 + 1) * NANOS_PER_DAY;
    as_agent().at(next).set();
    settle(w.pay(usdc(), acc("tomorrow.near"), U128(1), None));
    assert_eq!(w.get_pending().len(), 1);
    assert_eq!(w.get_agent(agent()).unwrap().holds_today, 1);
}

#[test]
fn expired_holds_free_the_slot_and_do_not_spend() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    for index in 0..3 {
        settle(w.pay(usdc(), acc(&format!("e{index}.near")), U128(1), None));
    }
    as_agent().at(T0 + HOLD_TTL_NS).set();
    assert_eq!(w.expire_holds(), U64(3));
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(0));
    settle(w.pay(usdc(), acc("fresh.near"), U128(1), None));
    assert_eq!(w.get_pending().len(), 1);
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""event":"payment_expired""#)));
}

#[test]
fn a_second_agent_can_hold_while_the_first_is_at_its_cap() {
    let mut w = setup();
    let other = acc("other.near");
    as_owner().set();
    w.set_agent(other.clone(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    enable_review(&mut w, 0);
    as_agent().set();
    for index in 0..3 {
        settle(w.pay(usdc(), acc(&format!("p{index}.near")), U128(1), None));
    }
    Ctx::new(other.clone()).set();
    settle(w.pay(usdc(), acc("other-payee.near"), U128(1), None));
    assert_eq!(w.get_pending().len(), 4);
    assert_eq!(w.get_spent(other), U128(0));
}

#[test]
#[should_panic(expected = "ERR_AMBIGUOUS_LIMITS")]
fn set_agent_refuses_one_limit_for_two_tokens() {
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc(), acc("wrap.near")]);
    as_owner().set();
    w.set_agent(agent(), U128(1), U128(1), vec![gateway()]);
}

#[test]
#[should_panic(expected = "ERR_TOKEN_LIMITS_UNSET")]
fn pay_without_a_per_token_limit_is_refused() {
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc(), acc("wrap.near")]);
    as_owner().set();
    w.set_agent(agent(), U128(0), U128(0), vec![gateway()]);
    as_agent().set();
    settle(w.pay(usdc(), gateway(), U128(1), None));
}

#[test]
#[should_panic(expected = "ERR_AGENT_INACTIVE")]
fn set_token_limits_refuses_an_unknown_agent() {
    let mut w = setup();
    as_owner().set();
    w.set_token_limits(acc("nobody.near"), usdc(), U128(1), U128(1));
}

#[test]
#[should_panic(expected = "ERR_TOKEN_NOT_ALLOWED")]
fn set_token_limits_refuses_a_token_that_is_not_allowlisted() {
    let mut w = setup();
    as_owner().set();
    w.set_token_limits(agent(), dai(), U128(1), U128(1));
}

#[test]
#[should_panic(expected = "ERR_INVALID_POLICY")]
fn set_token_limits_refuses_a_zero_per_call_limit() {
    let mut w = setup();
    as_owner().set();
    w.set_token_limits(agent(), usdc(), U128(0), U128(1));
}

#[test]
fn native_usdc_deposits_stop_at_one_hundred() {
    let usdc_mainnet = acc(USDC_MAINNET);
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc_mainnet.clone()]);
    let caps = w.get_config().deposit_caps;
    assert_eq!(caps.len(), 1);
    assert_eq!(caps[0].max_balance, U128(BETA_USDC_CAP));
    Ctx::new(usdc_mainnet.clone()).set();
    match w.ft_on_transfer(owner(), U128(BETA_USDC_CAP), String::new()) {
        PromiseOrValue::Value(U128(0)) => {}
        PromiseOrValue::Value(_) | PromiseOrValue::Promise(_) => {
            panic!("expected the deposit to be kept")
        }
    }
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = w.ft_on_transfer(owner(), U128(1), String::new());
    }));
    assert!(caught.is_err());
}

#[test]
#[should_panic(expected = "ERR_BETA_CAP")]
fn the_owner_cannot_raise_the_usdc_beta_cap() {
    let usdc_mainnet = acc(USDC_MAINNET);
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc_mainnet.clone()]);
    as_owner().set();
    w.set_deposit_cap(usdc_mainnet, U128(BETA_USDC_CAP + 1));
}

#[test]
fn the_owner_can_lower_the_beta_cap() {
    let usdc_mainnet = acc(USDC_MAINNET);
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc_mainnet.clone()]);
    as_owner().set();
    w.set_deposit_cap(usdc_mainnet.clone(), U128(10));
    assert_eq!(w.get_config().deposit_caps[0].max_balance, U128(10));
    Ctx::new(usdc_mainnet).set();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = w.ft_on_transfer(owner(), U128(11), String::new());
    }));
    assert!(caught.is_err());
}

#[test]
fn wrap_near_has_a_ten_token_beta_cap() {
    let wnear = acc(WRAP_NEAR);
    as_self().set();
    let w = PolicyWallet::new(owner(), vec![wnear.clone()]);
    let caps = w.get_config().deposit_caps;
    assert_eq!(caps[0].token, wnear);
    assert_eq!(caps[0].max_balance, U128(BETA_WNEAR_CAP));
}

#[test]
#[should_panic(expected = "ERR_PER_CALL_LIMIT")]
fn a_hold_above_the_per_call_limit_is_not_queued() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("big.near"), U128(PER_CALL + 1), None));
}

#[test]
#[should_panic(expected = "ERR_NOT_PENDING")]
fn reject_missing_payment_panics() {
    let mut w = setup();
    as_owner().set();
    w.reject_payment(U64(3));
}

#[test]
#[should_panic(expected = "ERR_NOT_OWNER")]
fn agent_with_one_yocto_cannot_approve() {
    let mut w = setup();
    as_agent().deposit(1).set();
    w.approve_payment(U64(0)).detach();
}

#[test]
#[should_panic(expected = "ERR_NOT_OWNER")]
fn agent_with_one_yocto_cannot_reject() {
    let mut w = setup();
    as_agent().deposit(1).set();
    w.reject_payment(U64(0));
}

#[test]
#[should_panic(expected = "ERR_NOT_OWNER")]
fn agent_with_one_yocto_cannot_set_review() {
    let mut w = setup();
    as_agent().deposit(1).set();
    w.set_review_policy(U128(1), true);
}

#[test]
#[should_panic(expected = "exactly 1 yoctoNEAR")]
fn owner_approve_without_deposit_is_refused() {
    let mut w = setup();
    Ctx::new(owner()).set();
    w.approve_payment(U64(0)).detach();
}

#[test]
#[should_panic(expected = "exactly 1 yoctoNEAR")]
fn owner_reject_with_two_yocto_is_refused() {
    let mut w = setup();
    Ctx::new(owner()).deposit(2).set();
    w.reject_payment(U64(0));
}

#[test]
#[should_panic(expected = "ERR_SELF_ACCOUNT")]
fn new_rejects_wallet_as_token() {
    as_self().set();
    PolicyWallet::new(owner(), vec![wallet()]);
}

#[test]
fn queued_payment_cannot_name_the_wallet_as_payee() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), wallet(), U128(1), None));
    }));
    let message = caught.expect_err("the wallet cannot be a payee");
    let text = message
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| message.downcast_ref::<&str>().copied())
        .unwrap_or("");
    assert!(text.contains("ERR_SELF_ACCOUNT"), "{text}");
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
fn approve_while_paused_keeps_the_hold_and_the_budget() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(10), None));
    as_owner().set();
    w.pause();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        w.approve_payment(U64(0)).detach();
    }));
    assert!(caught.is_err());
    assert_eq!(w.get_pending().len(), 1);
    // The hold never reserved the 10, so the budget is still empty.
    assert_eq!(w.get_spent(agent()), U128(0));
}

#[test]
#[should_panic(expected = "ERR_INSUFFICIENT_GAS")]
fn approve_with_too_little_gas() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(10), None));
    as_owner().gas(10).set();
    w.approve_payment(U64(0)).detach();
}

#[test]
fn second_approve_is_not_pending_and_the_spend_stays() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(10), None));
    as_owner().set();
    w.approve_payment(U64(0)).detach();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        w.approve_payment(U64(0)).detach();
    }));
    assert!(caught.is_err());
    assert!(w.get_pending().is_empty());
    assert_eq!(w.get_spent(agent()), U128(10));
}

#[test]
fn set_agent_restores_a_revoked_agent_without_resetting_the_day() {
    let mut w = setup();
    as_agent().set();
    pay(&mut w, 1_000);
    as_owner().set();
    w.revoke_agent(agent());
    w.set_agent(agent(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    let view = w.get_agent(agent()).unwrap();
    assert!(view.active);
    assert_eq!(view.spent_in_window, U128(1_000));
    as_agent().set();
    pay(&mut w, 1_000);
    assert_eq!(w.get_spent(agent()), U128(2_000));
}

#[test]
fn reject_on_the_next_day_before_rollover_is_stored_restores_the_old_window() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(4_000), None));
    // A few hours later, still inside the UTC day and inside the hold's life.
    as_owner().at(T0 + 3_600 * 1_000_000_000).set();
    w.reject_payment(U64(0));
    assert!(w.get_pending().is_empty());
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""release":"unreserved""#)));
    as_agent().at(T0 + 3_600 * 1_000_000_000).set();
    assert_eq!(w.get_spent(agent()), U128(0));
    pay(&mut w, PER_CALL);
    assert_eq!(w.get_spent(agent()), U128(PER_CALL));
}

#[test]
fn reject_after_the_window_has_rolled_does_not_touch_the_new_day() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(4_000), None));
    as_agent().at(T0 + NANOS_PER_DAY).set();
    // The new day drops the expired hold before the payment is reserved.
    pay(&mut w, 1_000);
    assert_eq!(w.get_spent(agent()), U128(1_000));
    assert!(w.get_pending().is_empty());
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""event":"payment_expired""#)));
}

#[test]
fn failed_transfer_after_approval_releases_the_hold() {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(4_000), None));
    as_owner().set();
    w.approve_payment(U64(0)).detach();
    as_self().set_with_result(PromiseResult::Failed);
    let settled = w.on_pay_complete(
        agent(),
        usdc(),
        acc("stranger.near"),
        U128(4_000),
        U64(0),
        U64(DAY0),
    );
    assert!(!settled);
    assert_eq!(w.get_spent(agent()), U128(0));
    assert!(events()
        .iter()
        .any(|event| event.contains(r#""event":"pay_failed""#)
            && event.contains(r#""release":"restored""#)));
}

#[test]
fn unapproved_holds_should_not_block_an_allowlisted_payment() {
    let mut w = setup();
    // Unknown payees are held. An allowlisted amount equal to the threshold
    // still settles; only a strictly greater amount waits.
    enable_review(&mut w, 30_000);
    as_agent().set();
    for index in 0..policy_core::MAX_OPEN_HOLDS_PER_AGENT as usize {
        let payee = acc(&format!("junk{index}.near"));
        // 20_000 each. Under the old rule three of these would reserve 60_000.
        settle(w.pay(usdc(), payee, U128(20_000), None));
    }
    assert_eq!(w.get_spent(agent()), U128(0));
    assert_eq!(
        w.get_pending().len(),
        policy_core::MAX_OPEN_HOLDS_PER_AGENT as usize
    );
    let blocked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), acc("junk-extra.near"), U128(20_000), None));
    }));
    assert!(blocked.is_err(), "a fourth open hold must be refused");
    settle(w.pay(usdc(), gateway(), U128(30_000), None));
    assert_eq!(w.get_spent(agent()), U128(30_000));
    assert_eq!(
        w.get_pending().len(),
        policy_core::MAX_OPEN_HOLDS_PER_AGENT as usize
    );
}

// ----- Trail of Bits skill run, 2026-11-14 ----------------------------------------

fn pay_token(w: &mut PolicyWallet, token: AccountId, amount: u128) {
    as_agent().set();
    settle(w.pay(token, gateway(), U128(amount), None));
}

fn setup_two_tokens() -> PolicyWallet {
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc(), dai()]);
    as_owner().set();
    w.set_agent(agent(), U128(0), U128(0), vec![gateway()]);
    w.set_token_limits(agent(), usdc(), U128(PER_CALL), U128(DAILY));
    w.set_token_limits(agent(), dai(), U128(PER_CALL), U128(DAILY));
    w
}

// C-SC-4: one token -> two tokens kept the token's spend in fields the
// multi-token path ignored, so set_token_limits started a fresh window.
#[test]
#[should_panic(expected = "ERR_DAILY_LIMIT")]
fn adding_a_token_does_not_reset_the_daily_cap() {
    let mut w = setup();
    for _ in 0..4 {
        pay_token(&mut w, usdc(), PER_CALL);
    }
    as_owner().set();
    w.set_tokens(vec![usdc(), dai()]);
    assert_eq!(w.get_token_spent(agent(), usdc()), U128(DAILY));
    w.set_token_limits(agent(), usdc(), U128(PER_CALL), U128(DAILY));
    assert_eq!(w.get_token_spent(agent(), usdc()), U128(DAILY));
    pay_token(&mut w, usdc(), PER_CALL);
}

// C-VA-2: two tokens -> one token rebuilt the policy from empty legacy
// fields and dropped the per-token spend.
#[test]
#[should_panic(expected = "ERR_DAILY_LIMIT")]
fn dropping_to_one_token_does_not_reset_the_daily_cap() {
    let mut w = setup_two_tokens();
    for _ in 0..4 {
        pay_token(&mut w, usdc(), PER_CALL);
    }
    as_owner().set();
    w.set_tokens(vec![usdc()]);
    w.set_agent(agent(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    w.set_token_limits(agent(), usdc(), U128(PER_CALL), U128(DAILY));
    assert_eq!(w.get_spent(agent()), U128(DAILY));
    assert_eq!(w.get_agent(agent()).unwrap().remaining, U128(0));
    pay_token(&mut w, usdc(), PER_CALL);
}

#[test]
fn a_removed_tokens_spend_survives_the_day_it_was_spent() {
    let mut w = setup_two_tokens();
    pay_token(&mut w, dai(), PER_CALL);
    as_owner().set();
    w.set_tokens(vec![usdc()]);
    assert!(w
        .get_agent(agent())
        .unwrap()
        .budgets
        .iter()
        .all(|b| b.token == usdc()));
    // A new token's budget does not prune a removed token that spent today.
    let other = acc("other.near");
    w.set_tokens(vec![usdc(), other.clone()]);
    w.set_token_limits(agent(), other, U128(PER_CALL), U128(DAILY));
    w.set_tokens(vec![usdc(), dai()]);
    assert_eq!(w.get_token_spent(agent(), dai()), U128(PER_CALL));
}

#[test]
fn a_removed_token_with_no_spend_today_is_pruned() {
    let mut w = setup_two_tokens();
    as_owner().set();
    w.set_tokens(vec![usdc()]);
    let other = acc("other.near");
    w.set_tokens(vec![usdc(), other.clone()]);
    w.set_token_limits(agent(), other, U128(PER_CALL), U128(DAILY));
    w.set_tokens(vec![usdc(), dai()]);
    // dai's budget was dropped, so dai has no limits until the owner sets them.
    assert!(w
        .get_agent(agent())
        .unwrap()
        .budgets
        .iter()
        .all(|b| b.token != dai()));
}

#[test]
#[should_panic(expected = "ERR_TOKEN_LIMITS_UNSET")]
fn switching_the_single_token_does_not_carry_limits_across_units() {
    let mut w = setup();
    as_owner().set();
    w.set_tokens(vec![dai()]);
    pay_token(&mut w, dai(), PER_CALL);
}

// C-SE-1: set_token_limits wrote active = true and silently undid a revoke.
#[test]
#[should_panic(expected = "ERR_AGENT_INACTIVE")]
fn set_token_limits_does_not_reactivate_a_revoked_agent() {
    let mut w = setup();
    as_owner().set();
    w.revoke_agent(agent());
    w.set_token_limits(agent(), usdc(), U128(1_000), U128(1_000));
    assert!(!w.get_agent(agent()).unwrap().active);
    pay_token(&mut w, usdc(), 1_000);
}

#[test]
fn set_agent_still_reactivates() {
    let mut w = setup();
    as_owner().set();
    w.revoke_agent(agent());
    w.set_agent(agent(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    assert!(w.get_agent(agent()).unwrap().active);
}

// C-ACB-2: the multi-token branch stored any number of payees.
#[test]
#[should_panic(expected = "ERR_INVALID_POLICY")]
fn multi_token_set_agent_refuses_too_many_payees() {
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![usdc(), dai()]);
    as_owner().set();
    let payees = (0..=MAX_PAYEES)
        .map(|i| acc(&format!("p{i}.near")))
        .collect();
    w.set_agent(agent(), U128(0), U128(0), payees);
}

// C-SC-6: custody only rose on deposits, so paying out never freed room.
#[test]
fn a_settled_payment_frees_deposit_headroom() {
    let mut w = setup();
    as_owner().set();
    w.set_deposit_cap(usdc(), U128(DAILY));
    Ctx::new(usdc()).set();
    let _ = w.ft_on_transfer(owner(), U128(DAILY), String::new());
    pay_token(&mut w, usdc(), PER_CALL);
    assert!(complete(
        &mut w,
        PromiseResult::Successful(vec![]),
        PER_CALL,
        DAY0,
        T0
    ));
    assert_eq!(
        w.get_config().deposit_caps[0].custody,
        U128(DAILY - PER_CALL)
    );
    Ctx::new(usdc()).set();
    let _ = w.ft_on_transfer(owner(), U128(PER_CALL), String::new());
    assert_eq!(w.get_config().deposit_caps[0].custody, U128(DAILY));
}

#[test]
fn a_failed_payment_leaves_custody_alone() {
    let mut w = setup();
    as_owner().set();
    w.set_deposit_cap(usdc(), U128(DAILY));
    Ctx::new(usdc()).set();
    let _ = w.ft_on_transfer(owner(), U128(DAILY), String::new());
    pay_token(&mut w, usdc(), PER_CALL);
    assert!(!complete(&mut w, PromiseResult::Failed, PER_CALL, DAY0, T0));
    assert_eq!(w.get_config().deposit_caps[0].custody, U128(DAILY));
}

fn held_stranger_payment(amount: u128) -> PolicyWallet {
    let mut w = setup();
    enable_review(&mut w, 0);
    as_agent().set();
    settle(w.pay(usdc(), acc("stranger.near"), U128(amount), None));
    assert_eq!(w.get_pending().len(), 1);
    w
}

#[test]
#[should_panic(expected = "ERR_TOKEN_NOT_ALLOWED")]
fn approve_refuses_a_token_removed_after_the_hold() {
    let mut w = held_stranger_payment(10);
    as_owner().set();
    w.set_tokens(vec![dai()]);
    w.approve_payment(U64(0)).detach();
}

#[test]
#[should_panic(expected = "ERR_NOT_PENDING")]
fn approve_refuses_a_hold_that_has_expired() {
    let mut w = held_stranger_payment(10);
    as_owner().at(T0 + HOLD_TTL_NS).set();
    w.approve_payment(U64(0)).detach();
}

#[test]
fn approve_works_until_the_last_nanosecond_before_expiry() {
    let mut w = held_stranger_payment(10);
    as_owner().at(T0 + HOLD_TTL_NS - 1).set();
    w.approve_payment(U64(0)).detach();
    assert!(w.get_pending().is_empty());
}

#[test]
#[should_panic(expected = "ERR_PER_CALL_LIMIT")]
fn approve_applies_a_per_call_limit_lowered_after_the_hold() {
    let mut w = held_stranger_payment(PER_CALL);
    as_owner().set();
    w.set_agent(agent(), U128(PER_CALL - 1), U128(DAILY), vec![gateway()]);
    w.approve_payment(U64(0)).detach();
}

#[test]
fn approval_the_next_day_reserves_and_releases_in_the_approval_day() {
    let mut w = held_stranger_payment(10);
    let next_day = (DAY0 + 1) * NANOS_PER_DAY;
    assert!(next_day - T0 < HOLD_TTL_NS);
    as_owner().at(next_day).set();
    w.approve_payment(U64(0)).detach();
    let (callback, _, args) = function_call(&get_created_receipts()[1]);
    assert_eq!(callback, "on_pay_complete");
    assert!(args.contains(&format!(r#""window_index":"{}""#, DAY0 + 1)));
}

#[test]
fn the_wallet_queue_stops_at_its_capacity_across_agents() {
    let mut w = setup();
    enable_review(&mut w, 0);
    let agents: Vec<AccountId> = (0..3).map(|i| acc(&format!("agent{i}.near"))).collect();
    as_owner().set();
    for id in &agents {
        w.set_agent(id.clone(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
    }
    for index in 0..MAX_PENDING {
        Ctx::new(agents[index / 3].clone()).set();
        settle(w.pay(usdc(), acc("stranger.near"), U128(1), None));
    }
    Ctx::new(agents[2].clone()).set();
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle(w.pay(usdc(), acc("stranger.near"), U128(1), None));
    }));
    let message = *refused.unwrap_err().downcast::<String>().unwrap();
    assert!(message.contains("ERR_REVIEW_QUEUE_FULL"), "{message}");
    assert_eq!(w.get_pending().len(), MAX_PENDING);
}

fn usdc_wallet_holding(amount: u128) -> PolicyWallet {
    let native: AccountId = USDC_MAINNET.parse().unwrap();
    as_self().set();
    let mut w = PolicyWallet::new(owner(), vec![native.clone()]);
    Ctx::new(native).set();
    settle_deposit(w.ft_on_transfer(owner(), U128(amount), String::new()));
    w
}

fn settle_deposit(result: PromiseOrValue<U128>) {
    assert!(matches!(result, PromiseOrValue::Value(U128(0))));
}

#[test]
fn removing_and_readding_a_token_keeps_its_deposit_count() {
    let native: AccountId = USDC_MAINNET.parse().unwrap();
    let mut w = usdc_wallet_holding(BETA_USDC_CAP);
    as_owner().set();
    w.set_tokens(vec![dai()]);
    w.set_tokens(vec![native.clone()]);
    Ctx::new(native).set();
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle_deposit(w.ft_on_transfer(owner(), U128(1), String::new()));
    }));
    assert!(refused.is_err());
}

#[test]
fn a_withdrawal_frees_deposit_headroom_and_a_failed_one_does_not() {
    let native: AccountId = USDC_MAINNET.parse().unwrap();
    let mut w = usdc_wallet_holding(BETA_USDC_CAP);
    as_self().set_with_result(PromiseResult::Failed);
    assert!(!w.on_withdraw_complete(native.clone(), U128(5), owner()));
    assert_eq!(w.get_config().deposit_caps[0].custody, U128(BETA_USDC_CAP));
    as_self().set_with_result(PromiseResult::Successful(vec![]));
    assert!(w.on_withdraw_complete(native, U128(5), owner()));
    assert_eq!(
        w.get_config().deposit_caps[0].custody,
        U128(BETA_USDC_CAP - 5)
    );
}

#[test]
#[should_panic(expected = "ERR_SELF_ACCOUNT")]
fn set_agent_rejects_wallet_as_agent() {
    let mut w = setup();
    as_owner().set();
    w.set_agent(wallet(), U128(PER_CALL), U128(DAILY), vec![gateway()]);
}

// The mocked runtime does not enforce #[private], so the attribute itself is checked.
#[test]
fn every_callback_is_private() {
    let source = include_str!("lib.rs").replace("\r\n", "\n");
    let callbacks: Vec<_> = source.match_indices("    pub fn on_").collect();
    assert_eq!(callbacks.len(), 3);
    for (at, _) in callbacks {
        assert!(
            source[..at].ends_with("    #[private]\n"),
            "{}",
            &source[at..at + 40]
        );
    }
}
