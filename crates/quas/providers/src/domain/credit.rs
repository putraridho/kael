//! What a pay-per-token account has left to spend, and what that says about routing: an
//! account that cannot pay is not routed to, and a later reading that shows credit ends the
//! hold a "no credit" failure left.

/// A balance as the service reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    /// The balance for display: `$12.34 left`.
    pub text: String,
    /// False when the service says the balance cannot pay for a request.
    pub spendable: bool,
}

/// A balance and when it was read (epoch ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditReading {
    pub credit: Credit,
    pub at_ms: u64,
}

impl CreditReading {
    /// Whether the account could not pay when this was read.
    pub fn empty(&self) -> bool {
        !self.credit.spendable
    }

    /// Whether this reading ends a "no credit" hold that began at `failed_at_ms`: it was read
    /// after the failure and shows credit. An older reading proves nothing: the request that
    /// failed was newer than it.
    pub fn ends_hold(&self, failed_at_ms: u64) -> bool {
        self.credit.spendable && self.at_ms > failed_at_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(spendable: bool, at_ms: u64) -> CreditReading {
        CreditReading { credit: Credit { text: "$1.00 left".into(), spendable }, at_ms }
    }

    #[test]
    fn only_a_newer_reading_with_credit_ends_a_hold() {
        assert!(reading(true, 200).ends_hold(100));
        assert!(!reading(true, 100).ends_hold(100), "read no later than the failure");
        assert!(!reading(true, 50).ends_hold(100));
        assert!(!reading(false, 200).ends_hold(100));
        assert!(reading(false, 200).empty());
        assert!(!reading(true, 200).empty());
    }
}
