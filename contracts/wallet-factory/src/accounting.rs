#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteError {
    Overflow,
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flows {
    pub excess_refund: u128,
    pub storage_locked: u128,
    pub fee_to_recipient: u128,
    pub callback_refund: u128,
    pub runtime_refund: u128,
}

impl Flows {
    pub fn user_refund(self) -> u128 {
        self.excess_refund
            .saturating_add(self.callback_refund)
            .saturating_add(self.runtime_refund)
    }

    pub fn conserves(self, attached: u128) -> bool {
        let mut sum = 0u128;
        for part in [
            self.excess_refund,
            self.storage_locked,
            self.fee_to_recipient,
            self.callback_refund,
            self.runtime_refund,
        ] {
            sum = match sum.checked_add(part) {
                Some(n) => n,
                None => return false,
            };
        }
        sum == attached
    }
}

pub fn required_deposit(fee: u128, storage: u128) -> Result<u128, QuoteError> {
    fee.checked_add(storage).ok_or(QuoteError::Overflow)
}

pub fn settle(
    attached: u128,
    fee: u128,
    storage: u128,
    created: bool,
) -> Result<Flows, QuoteError> {
    let cost = match required_deposit(fee, storage) {
        Ok(cost) => cost,
        Err(QuoteError::Overflow) => return Err(QuoteError::Overflow),
        Err(QuoteError::Short) => unreachable!("required_deposit does not return Short"),
    };
    if attached < cost {
        return Ok(Flows {
            excess_refund: 0,
            storage_locked: 0,
            fee_to_recipient: 0,
            callback_refund: 0,
            runtime_refund: attached,
        });
    }
    let excess = attached - cost;
    if created {
        Ok(Flows {
            excess_refund: excess,
            storage_locked: storage,
            fee_to_recipient: fee,
            callback_refund: 0,
            runtime_refund: 0,
        })
    } else {
        Ok(Flows {
            excess_refund: excess,
            storage_locked: 0,
            fee_to_recipient: 0,
            callback_refund: cost,
            runtime_refund: 0,
        })
    }
}

pub fn wallet_account_id(parent: &str, name: &str) -> Result<String, &'static str> {
    if !(2..=32).contains(&name.len()) {
        return Err("name length");
    }
    let bytes = name.as_bytes();
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
    {
        return Err("name characters");
    }
    if bytes[0] == b'-'
        || bytes[0] == b'_'
        || bytes[bytes.len() - 1] == b'-'
        || bytes[bytes.len() - 1] == b'_'
    {
        return Err("name separator");
    }
    if parent.is_empty() || parent.len() + 1 + name.len() > 64 {
        return Err("account length");
    }
    if parent.contains(' ') {
        return Err("parent");
    }
    Ok(format!("{name}.{parent}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn fee_excess_and_failure_refunds_are_exact(
            fee in 0u128..=u128::MAX / 4,
            storage in 0u128..=u128::MAX / 4,
            extra in 0u128..=u128::MAX / 4,
            shortfall in 1u128..=1_000_000_000_000_000_000,
            created in any::<bool>(),
        ) {
            let cost = fee + storage;
            let attached_ok = cost + extra;
            let flows = settle(attached_ok, fee, storage, created).unwrap();
            prop_assert!(flows.conserves(attached_ok));
            prop_assert_eq!(flows.runtime_refund, 0);
            prop_assert_eq!(flows.excess_refund, extra);
            if created {
                prop_assert_eq!(flows.fee_to_recipient, fee);
                prop_assert_eq!(flows.storage_locked, storage);
                prop_assert_eq!(flows.callback_refund, 0);
                prop_assert_eq!(flows.user_refund(), extra);
            } else {
                prop_assert_eq!(flows.fee_to_recipient, 0);
                prop_assert_eq!(flows.storage_locked, 0);
                prop_assert_eq!(flows.callback_refund, cost);
                prop_assert_eq!(flows.user_refund(), attached_ok);
            }

            let short = cost.saturating_sub(shortfall);
            if short < cost {
                let flows = settle(short, fee, storage, created).unwrap();
                prop_assert!(flows.conserves(short));
                prop_assert_eq!(flows.fee_to_recipient, 0);
                prop_assert_eq!(flows.storage_locked, 0);
                prop_assert_eq!(flows.excess_refund, 0);
                prop_assert_eq!(flows.callback_refund, 0);
                prop_assert_eq!(flows.user_refund(), short);
            }
        }

        #[test]
        fn overflow_is_refused(fee in (u128::MAX / 2)..=u128::MAX, storage in (u128::MAX / 2)..=u128::MAX) {
            prop_assume!(fee.checked_add(storage).is_none());
            prop_assert_eq!(required_deposit(fee, storage), Err(QuoteError::Overflow));
            prop_assert!(settle(u128::MAX, fee, storage, true).is_err());
        }
    }

    proptest! {
        #[test]
        fn valid_names_round_trip(body in "[a-z0-9][a-z0-9]{0,30}") {
            let name = body;
            prop_assume!(name.len() >= 2);
            let id = wallet_account_id("triagepay.hlpok1lad.tg", &name).unwrap();
            prop_assert!(id.ends_with(".triagepay.hlpok1lad.tg"));
            prop_assert!(id.len() <= 64);
            prop_assert_eq!(id, format!("{name}.triagepay.hlpok1lad.tg"));
        }

        #[test]
        fn garbage_names_are_rejected(name in "\\PC{0,40}") {
            let ok = wallet_account_id("triagepay.hlpok1lad.tg", &name);
            let bytes_ok = (2..=32).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
                && !name.starts_with('-')
                && !name.starts_with('_')
                && !name.ends_with('-')
                && !name.ends_with('_');
            prop_assert_eq!(ok.is_ok(), bytes_ok);
        }
    }

    #[test]
    fn the_documented_fee_and_a_zero_storage_still_conserve() {
        let fee = 1_000_000_000_000_000_000_000_000;
        let flows = settle(fee + 5, fee, 0, true).unwrap();
        assert_eq!(flows.fee_to_recipient, fee);
        assert_eq!(flows.excess_refund, 5);
        assert!(flows.conserves(fee + 5));
        let failed = settle(fee + 5, fee, 0, false).unwrap();
        assert_eq!(failed.user_refund(), fee + 5);
        assert_eq!(failed.fee_to_recipient, 0);
    }
}
