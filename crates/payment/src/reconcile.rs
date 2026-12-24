use crate::types::{AssetId, DepositIntent, Observation};
use aps_core::Amount;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileOutcome {
    StillPending,
    Fund {
        tx_ref: String,
    },
    Mismatch {
        expected_amount: Amount,
        observed_amount: Amount,
        expected_asset: AssetId,
        observed_asset: AssetId,
    },
    Expired,
    Rejected {
        reason: String,
    },
}

pub fn reconcile(intent: &DepositIntent, observation: &Observation) -> ReconcileOutcome {
    match observation {
        Observation::Pending => ReconcileOutcome::StillPending,
        Observation::Expired => ReconcileOutcome::Expired,
        Observation::Rejected { reason } => ReconcileOutcome::Rejected {
            reason: reason.clone(),
        },
        Observation::Confirmed {
            tx_ref,
            asset_id,
            amount,
        } => {
            if *asset_id != intent.asset_id || *amount != intent.amount {
                return ReconcileOutcome::Mismatch {
                    expected_amount: intent.amount,
                    observed_amount: *amount,
                    expected_asset: intent.asset_id.clone(),
                    observed_asset: asset_id.clone(),
                };
            }
            ReconcileOutcome::Fund {
                tx_ref: tx_ref.clone(),
            }
        }
    }
}
