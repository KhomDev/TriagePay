pub mod accounting;

#[cfg(test)]
mod tests;

use accounting::{required_deposit, wallet_account_id, QuoteError};
#[cfg(feature = "global-contracts")]
use near_sdk::json_types::Base64VecU8;
use near_sdk::json_types::U128;
use near_sdk::{assert_one_yocto, env, near, AccountId, Gas, NearToken, PanicOnDefault, Promise};

pub const SERVICE_FEE: u128 = 1_000_000_000_000_000_000_000_000;
pub const DEFAULT_FEE_RECIPIENT: &str = "hlpok1lad.tg";
pub const FACTORY_ACCOUNT: &str = "triagepay.hlpok1lad.tg";
pub const USDC_MAINNET: &str = "17208628f84f5d6ad33f0da3bbbeb27ffcb398eac501a31bd6ad2011e36133a1";
pub const WRAP_NEAR: &str = "wrap.near";

pub const STORAGE_BYTE_COST: u128 = 10_000_000_000_000_000_000;
pub const WALLET_STATE_BYTES: u64 = 1_000;
pub const WORKING_BALANCE: u128 = 300_000_000_000_000_000_000_000;

pub const WALLET_CODE_LEN: u64 = 219_653;
pub const WALLET_CODE_SHA256: &str =
    "cb4f94697d30bf18b3f887694ec78b9eeb6992a508e02ea4c3cb39b212fc5974";
#[cfg(not(feature = "global-contracts"))]
const WALLET_CODE_ZLIB: &[u8] = include_bytes!("../res/policy_wallet.wasm.zlib");

const GAS_INIT: Gas = Gas::from_tgas(40);
const GAS_CALLBACK: Gas = Gas::from_tgas(30);
#[cfg(feature = "global-contracts")]
const GAS_PUBLISH: Gas = Gas::from_tgas(50);
const GAS_MIN_CREATE: Gas = Gas::from_tgas(250);

const ERR_NOT_OWNER: &str = "ERR_NOT_OWNER";
const ERR_PAUSED: &str = "ERR_PAUSED";
#[cfg(feature = "global-contracts")]
const ERR_CODE_UNSET: &str = "ERR_CODE_UNSET";
const ERR_BAD_NAME: &str = "ERR_BAD_NAME";
const ERR_INSUFFICIENT_DEPOSIT: &str = "ERR_INSUFFICIENT_DEPOSIT";
const ERR_BAD_FEE: &str = "ERR_BAD_FEE";
const ERR_TOO_MANY_TOKENS: &str = "ERR_TOO_MANY_TOKENS";
#[cfg(feature = "global-contracts")]
const ERR_BAD_HASH: &str = "ERR_BAD_HASH";
#[cfg(feature = "global-contracts")]
const ERR_BAD_CODE: &str = "ERR_BAD_CODE";
const ERR_INSUFFICIENT_GAS: &str = "ERR_INSUFFICIENT_GAS";

#[near(contract_state)]
#[derive(PanicOnDefault)]
pub struct WalletFactory {
    owner: AccountId,
    fee: u128,
    fee_recipient: AccountId,
    code_hash: Option<[u8; 32]>,
    paused: bool,
    default_tokens: Vec<AccountId>,
    wallets_created: u64,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateCostView {
    pub fee: U128,
    pub code: U128,
    pub state: U128,
    pub working: U128,
    pub storage: U128,
    pub total: U128,
    pub paused: bool,
    pub fee_recipient: AccountId,
    pub code_bytes: u64,
    pub code_hash_hex: Option<String>,
}

#[near(serializers = [json])]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryConfigView {
    pub owner: AccountId,
    pub fee: U128,
    pub fee_recipient: AccountId,
    pub paused: bool,
    pub default_tokens: Vec<AccountId>,
    pub wallets_created: u64,
    pub code_hash_hex: Option<String>,
    pub storage_bytes: u64,
    pub code_bytes: u64,
    pub working_balance: U128,
}

#[near(event_json(standard = "triagepay_factory"))]
pub enum FactoryEvent {
    #[event_version("1.0.0")]
    WalletCreated {
        wallet_id: AccountId,
        owner: AccountId,
        fee: U128,
        storage: U128,
    },
    #[event_version("1.0.0")]
    WalletCreationFailed {
        wallet_id: AccountId,
        owner: AccountId,
        refunded: U128,
    },
}

fn fail(code: &str, description: &str) -> ! {
    env::panic_str(&format!("{code}: {description}"))
}

fn byte_cost(bytes: u64) -> u128 {
    u128::from(bytes) * STORAGE_BYTE_COST
}

pub fn wallet_code_bytes() -> u64 {
    #[cfg(feature = "global-contracts")]
    {
        0
    }
    #[cfg(not(feature = "global-contracts"))]
    {
        WALLET_CODE_LEN
    }
}

pub fn embedded_wallet_code() -> Vec<u8> {
    #[cfg(feature = "global-contracts")]
    {
        Vec::new()
    }
    #[cfg(not(feature = "global-contracts"))]
    {
        let code = miniz_oxide::inflate::decompress_to_vec_zlib(WALLET_CODE_ZLIB)
            .unwrap_or_else(|_| env::panic_str("ERR_BAD_CODE: wallet wasm"));
        // Fail closed if the committed blob and the published digest ever
        // disagree: the stake is priced from WALLET_CODE_LEN, and users are
        // told WALLET_CODE_SHA256 (ToB C-SE-4).
        if code.len() as u64 != WALLET_CODE_LEN || !digest_matches(&env::sha256(&code)) {
            env::panic_str("ERR_BAD_CODE: wallet wasm does not match WALLET_CODE_SHA256");
        }
        code
    }
}

#[cfg(not(feature = "global-contracts"))]
fn digest_matches(digest: &[u8]) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let expected = WALLET_CODE_SHA256.as_bytes();
    digest.len() * 2 == expected.len()
        && digest.iter().enumerate().all(|(i, byte)| {
            expected[2 * i] == HEX[usize::from(byte >> 4)]
                && expected[2 * i + 1] == HEX[usize::from(byte & 0x0f)]
        })
}

pub fn stake_yocto() -> u128 {
    byte_cost(wallet_code_bytes())
        .saturating_add(byte_cost(WALLET_STATE_BYTES))
        .saturating_add(WORKING_BALANCE)
}

#[cfg(feature = "global-contracts")]
fn parse_hash(hex_hash: &str) -> [u8; 32] {
    if hex_hash.len() != 64 || !hex_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        fail(ERR_BAD_HASH, "code hash must be 64 hex characters");
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&hex_hash[i * 2..i * 2 + 2], 16)
            .unwrap_or_else(|_| fail(ERR_BAD_HASH, "code hash must be 64 hex characters"));
    }
    out
}

fn hex_hash(hash: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in hash {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[near]
impl WalletFactory {
    #[init]
    #[private]
    pub fn new(owner: AccountId, fee_recipient: AccountId, default_tokens: Vec<AccountId>) -> Self {
        if default_tokens.len() > 8 {
            fail(ERR_TOO_MANY_TOKENS, "at most 8 default tokens");
        }
        Self {
            owner,
            fee: SERVICE_FEE,
            fee_recipient,
            code_hash: None,
            paused: false,
            default_tokens,
            wallets_created: 0,
        }
    }

    #[payable]
    pub fn create_wallet(&mut self, name: String) -> Promise {
        if self.paused {
            fail(ERR_PAUSED, "wallet creation is paused");
        }
        if env::prepaid_gas() < GAS_MIN_CREATE {
            fail(ERR_INSUFFICIENT_GAS, "attach at least 250 TGas");
        }
        #[cfg(feature = "global-contracts")]
        let hash = self
            .code_hash
            .unwrap_or_else(|| fail(ERR_CODE_UNSET, "publish the wallet code first"));
        let wallet_id: AccountId = wallet_account_id(env::current_account_id().as_str(), &name)
            .unwrap_or_else(|_| fail(ERR_BAD_NAME, "name is not a valid wallet name"))
            .parse()
            .unwrap_or_else(|_| fail(ERR_BAD_NAME, "name is not a valid account id"));
        let storage = stake_yocto();
        let fee = self.fee;
        let cost = match required_deposit(fee, storage) {
            Ok(cost) => cost,
            Err(QuoteError::Overflow) => fail(ERR_BAD_FEE, "fee plus storage overflows"),
            Err(QuoteError::Short) => unreachable!("required_deposit does not return Short"),
        };
        let attached = env::attached_deposit().as_yoctonear();
        if attached < cost {
            fail(
                ERR_INSUFFICIENT_DEPOSIT,
                &format!("attach at least {cost} yoctoNEAR"),
            );
        }
        let excess = attached - cost;
        let user = env::predecessor_account_id();
        if excess > 0 {
            Promise::new(user.clone())
                .transfer(NearToken::from_yoctonear(excess))
                .detach();
        }
        let args = near_sdk::serde_json::json!({
            "owner": user,
            "tokens": self.default_tokens,
        })
        .to_string()
        .into_bytes();
        let created = Promise::new(wallet_id.clone())
            .create_account()
            .transfer(NearToken::from_yoctonear(storage));
        #[cfg(feature = "global-contracts")]
        let created = created.use_global_contract(hash);
        #[cfg(not(feature = "global-contracts"))]
        let created = created.deploy_contract(embedded_wallet_code());
        created
            .function_call("new", args, NearToken::from_yoctonear(0), GAS_INIT)
            .then(
                Self::ext(env::current_account_id())
                    .with_static_gas(GAS_CALLBACK)
                    .on_wallet_created(user, wallet_id, U128(fee), U128(storage)),
            )
    }

    // Must not panic: a panic here rolls back the user's refund and leaves their NEAR in the factory.
    #[private]
    pub fn on_wallet_created(
        &mut self,
        user: AccountId,
        wallet_id: AccountId,
        fee: U128,
        storage: U128,
    ) {
        let failed = matches!(
            env::promise_result_checked(0, 0),
            Err(near_sdk::PromiseError::Failed)
        );
        if failed {
            let refund = fee.0.saturating_add(storage.0);
            if refund > 0 {
                Promise::new(user.clone())
                    .transfer(NearToken::from_yoctonear(refund))
                    .detach();
            }
            FactoryEvent::WalletCreationFailed {
                wallet_id,
                owner: user,
                refunded: U128(refund),
            }
            .emit();
            return;
        }
        self.wallets_created = self.wallets_created.saturating_add(1);
        if fee.0 > 0 {
            Promise::new(self.fee_recipient.clone())
                .transfer(NearToken::from_yoctonear(fee.0))
                .detach();
        }
        FactoryEvent::WalletCreated {
            wallet_id,
            owner: user,
            fee,
            storage,
        }
        .emit();
    }

    #[cfg(feature = "global-contracts")]
    #[payable]
    pub fn publish_wallet_code(&mut self, code: Base64VecU8) -> Promise {
        self.assert_owner();
        if code.0.is_empty() {
            fail(ERR_BAD_CODE, "wallet code is empty");
        }
        let digest = env::sha256(&code.0);
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&digest);
        Promise::new(env::current_account_id())
            .deploy_global_contract(code.0)
            .then(
                Self::ext(env::current_account_id())
                    .with_static_gas(GAS_PUBLISH)
                    .on_code_published(hash.to_vec()),
            )
    }

    #[cfg(feature = "global-contracts")]
    #[private]
    pub fn on_code_published(&mut self, hash: Vec<u8>) {
        if hash.len() != 32 {
            return;
        }
        if matches!(
            env::promise_result_checked(0, 0),
            Err(near_sdk::PromiseError::Failed)
        ) {
            return;
        }
        let mut code_hash = [0u8; 32];
        code_hash.copy_from_slice(&hash);
        self.code_hash = Some(code_hash);
    }

    #[cfg(feature = "global-contracts")]
    #[payable]
    pub fn update_wallet_code_hash(&mut self, code_hash_hex: String) {
        self.assert_owner();
        self.code_hash = Some(parse_hash(&code_hash_hex));
    }

    #[payable]
    pub fn set_fee(&mut self, fee: U128) {
        self.assert_owner();
        if required_deposit(fee.0, stake_yocto()).is_err() {
            fail(ERR_BAD_FEE, "fee plus storage overflows");
        }
        self.fee = fee.0;
    }

    #[payable]
    pub fn set_fee_recipient(&mut self, fee_recipient: AccountId) {
        self.assert_owner();
        if fee_recipient == env::current_account_id() {
            fail(ERR_BAD_FEE, "the factory cannot be its own fee recipient");
        }
        self.fee_recipient = fee_recipient;
    }

    #[payable]
    pub fn pause_creation(&mut self) {
        self.assert_owner();
        self.paused = true;
    }

    #[payable]
    pub fn resume_creation(&mut self) {
        self.assert_owner();
        self.paused = false;
    }

    pub fn get_create_cost(&self) -> CreateCostView {
        let code = byte_cost(wallet_code_bytes());
        let state = byte_cost(WALLET_STATE_BYTES);
        let working = WORKING_BALANCE;
        let storage = code.saturating_add(state).saturating_add(working);
        let total = required_deposit(self.fee, storage).unwrap_or(u128::MAX);
        CreateCostView {
            fee: U128(self.fee),
            code: U128(code),
            state: U128(state),
            working: U128(working),
            storage: U128(storage),
            total: U128(total),
            paused: self.paused,
            fee_recipient: self.fee_recipient.clone(),
            code_bytes: wallet_code_bytes(),
            code_hash_hex: self.code_hash.as_ref().map(hex_hash),
        }
    }

    pub fn get_config(&self) -> FactoryConfigView {
        FactoryConfigView {
            owner: self.owner.clone(),
            fee: U128(self.fee),
            fee_recipient: self.fee_recipient.clone(),
            paused: self.paused,
            default_tokens: self.default_tokens.clone(),
            wallets_created: self.wallets_created,
            code_hash_hex: self.code_hash.as_ref().map(hex_hash),
            storage_bytes: WALLET_STATE_BYTES,
            code_bytes: wallet_code_bytes(),
            working_balance: U128(WORKING_BALANCE),
        }
    }

    pub fn get_wallet_id(&self, name: String) -> Option<String> {
        wallet_account_id(env::current_account_id().as_str(), &name).ok()
    }

    fn assert_owner(&self) {
        assert_one_yocto();
        if env::predecessor_account_id() != self.owner {
            fail(ERR_NOT_OWNER, "only the owner can call this method");
        }
    }
}
