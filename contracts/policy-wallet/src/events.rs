use near_sdk::json_types::{U128, U64};
use near_sdk::{near, AccountId};

pub const EVENT_STANDARD: &str = "aps_policy_wallet";
pub const EVENT_VERSION: &str = "1.0.0";

#[near(serializers = [json])]
#[serde(rename_all = "snake_case")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseStatus {
    Restored,
    WindowExpired,
    Mismatch,
    Unreserved,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBalance {
    pub token: AccountId,
    pub balance: Option<U128>,
}

#[near(event_json(standard = "aps_policy_wallet"))]
pub enum WalletEvent {
    #[event_version("1.0.0")]
    PayRequested {
        payment_id: U64,
        agent_id: AccountId,
        token: AccountId,
        receiver_id: AccountId,
        amount: U128,
        window_index: U64,
    },
    #[event_version("1.0.0")]
    PaySettled {
        payment_id: U64,
        agent_id: AccountId,
        token: AccountId,
        receiver_id: AccountId,
        amount: U128,
    },
    #[event_version("1.0.0")]
    PayFailed {
        payment_id: U64,
        agent_id: AccountId,
        token: AccountId,
        receiver_id: AccountId,
        amount: U128,
        release: ReleaseStatus,
    },
    #[event_version("1.0.0")]
    AgentSet {
        agent_id: AccountId,
        per_call_max: U128,
        daily_max: U128,
        payees: Vec<AccountId>,
    },
    #[event_version("1.0.0")]
    AgentRevoked { agent_id: AccountId },
    #[event_version("1.0.0")]
    TokensSet { tokens: Vec<AccountId> },
    #[event_version("1.0.0")]
    Paused { by: AccountId },
    #[event_version("1.0.0")]
    Unpaused { by: AccountId },
    #[event_version("1.0.0")]
    Funded {
        token: AccountId,
        sender_id: AccountId,
        amount: U128,
    },
    #[event_version("1.0.0")]
    Withdrawn {
        token: AccountId,
        amount: U128,
        to: AccountId,
    },
    #[event_version("1.0.0")]
    Closed { beneficiary: AccountId },
    #[event_version("1.0.0")]
    CloseRefused { tokens: Vec<TokenBalance> },
    #[event_version("1.0.0")]
    PaymentQueued {
        payment_id: U64,
        agent_id: AccountId,
        token: AccountId,
        receiver_id: AccountId,
        amount: U128,
        reason: String,
    },
    #[event_version("1.0.0")]
    PaymentExpired {
        payment_id: U64,
        agent_id: AccountId,
    },
    #[event_version("1.0.0")]
    PaymentRejected {
        payment_id: U64,
        agent_id: AccountId,
        release: ReleaseStatus,
    },
    #[event_version("1.0.0")]
    WithdrawFailed {
        token: AccountId,
        amount: U128,
        to: AccountId,
    },
}
