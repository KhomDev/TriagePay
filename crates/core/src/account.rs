use crate::money::Amount;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Balances {
    pub available: Amount,
    pub reserved: Amount,
    pub settled_total: Amount,
    pub refunded_total: Amount,
    pub deposited_total: Amount,
}

impl Balances {
    pub fn is_conserved(&self) -> bool {
        match self
            .available
            .checked_add(self.reserved)
            .and_then(|sum| sum.checked_add(self.settled_total))
        {
            Ok(active) => active == self.deposited_total,
            Err(_) => false,
        }
    }
}
