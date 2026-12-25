use aps_core::{
    Amount, Balances, DepositReceipt, JobSnapshot, RefundReceipt, Reservation, Settlement,
    SETTLEMENT_DECIMALS,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct AmountJson {
    pub atomic: String,
    pub decimal: String,
}

impl From<Amount> for AmountJson {
    fn from(amount: Amount) -> Self {
        Self {
            atomic: amount.atomic().to_string(),
            decimal: amount.format(SETTLEMENT_DECIMALS),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BalancesJson {
    pub available: AmountJson,
    pub reserved: AmountJson,
    pub settled_total: AmountJson,
    pub refunded_total: AmountJson,
    pub deposited_total: AmountJson,
}

impl From<Balances> for BalancesJson {
    fn from(balances: Balances) -> Self {
        Self {
            available: balances.available.into(),
            reserved: balances.reserved.into(),
            settled_total: balances.settled_total.into(),
            refunded_total: balances.refunded_total.into(),
            deposited_total: balances.deposited_total.into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepositRequest {
    pub amount_atomic: String,
    pub idempotency_key: String,
}

#[derive(Debug, Serialize)]
pub struct DepositReceiptJson {
    pub account: String,
    pub credited: AmountJson,
    pub replayed: bool,
    pub balances: BalancesJson,
}

impl From<DepositReceipt> for DepositReceiptJson {
    fn from(receipt: DepositReceipt) -> Self {
        Self {
            account: receipt.account,
            credited: receipt.credited.into(),
            replayed: receipt.replayed,
            balances: receipt.balances.into(),
        }
    }
}

pub(crate) fn parse_amount_atomic(raw: &str) -> Result<Amount, crate::error::ApiError> {
    let digits_only = raw.bytes().all(|byte| byte.is_ascii_digit());
    let units = raw.parse::<u128>().ok().filter(|_| digits_only);
    units.map(Amount::from_atomic).ok_or_else(|| {
        crate::error::ApiError::validation(format!(
            "amount_atomic must be a decimal string of non-negative integer atomic units, got {raw:?}"
        ))
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReservationRequest {
    pub account_id: String,
    pub sku: String,
    #[serde(default)]
    pub amount_atomic: Option<String>,
    pub idempotency_key: String,
}

#[derive(Debug, Serialize)]
pub struct ReservationJson {
    pub job_id: String,
    pub account: String,
    pub sku: String,
    pub reserved: AmountJson,
    pub replayed: bool,
    pub balances: BalancesJson,
}

impl From<Reservation> for ReservationJson {
    fn from(reservation: Reservation) -> Self {
        Self {
            job_id: reservation.job_id.to_string(),
            account: reservation.account,
            sku: reservation.sku,
            reserved: reservation.reserved.into(),
            replayed: reservation.replayed,
            balances: reservation.balances.into(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementRequest {
    pub report_hash_hex: String,
}

#[derive(Debug, Serialize)]
pub struct SettlementJson {
    pub job_id: String,
    pub charged: AmountJson,
    pub report_hash_hex: String,
    pub replayed: bool,
    pub balances: BalancesJson,
}

impl From<Settlement> for SettlementJson {
    fn from(settlement: Settlement) -> Self {
        Self {
            job_id: settlement.job_id.to_string(),
            charged: settlement.charged.into(),
            report_hash_hex: settlement.report_hash.to_hex(),
            replayed: settlement.replayed,
            balances: settlement.balances.into(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefundRequest {
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct RefundReceiptJson {
    pub job_id: String,
    pub refunded: AmountJson,
    pub reason: String,
    pub replayed: bool,
    pub balances: BalancesJson,
}

impl From<RefundReceipt> for RefundReceiptJson {
    fn from(receipt: RefundReceipt) -> Self {
        Self {
            job_id: receipt.job_id.to_string(),
            refunded: receipt.refunded.into(),
            reason: receipt.reason,
            replayed: receipt.replayed,
            balances: receipt.balances.into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct JobSnapshotJson {
    pub job_id: String,
    pub account: String,
    pub sku: String,
    pub amount: AmountJson,
    pub state: String,
    pub settlement: Option<SettlementJson>,
    pub refund: Option<RefundReceiptJson>,
}

impl From<JobSnapshot> for JobSnapshotJson {
    fn from(snapshot: JobSnapshot) -> Self {
        Self {
            job_id: snapshot.job_id.to_string(),
            account: snapshot.account,
            sku: snapshot.sku,
            amount: snapshot.amount.into(),
            state: snapshot.state.to_string(),
            settlement: snapshot.settlement.map(Into::into),
            refund: snapshot.refund.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct JobStateJson {
    pub job_id: String,
    pub state: String,
}
