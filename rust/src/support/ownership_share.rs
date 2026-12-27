//! The user's slice of an amount: `App\Support\OwnershipShare` and its SQL twin on
//! `App\Models\Transaction`.
//!
//! Worked out in integers, in hundredths of a percent, so a two-decimal share such as 35.71 %
//! rounds exactly like `MySQL`'s decimal arithmetic does: per amount, half away from zero.

use laravel::numeric::Decimal;

/// A transaction amount reduced to the user's share of it (`OWNED_AMOUNT_SQL`), rounding per row as
/// [`OwnershipShare::of`] does. Only valid on queries that join the owning `accounts`.
pub const OWNED_AMOUNT_SQL: &str = "round(transactions.amount * coalesce(transactions.ownership_percentage, accounts.ownership_percentage, 100) / 100)";

/// A share, from none to all of an amount, in hundredths of a percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnershipShare(i64);

impl OwnershipShare {
    const FULL: Self = Self(10_000);

    /// The share that applies to a transaction: its own when it has one, else its account's, else
    /// all of it.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, reason = "a decimal(5,2) column, in hundredths")]
    pub fn effective(own: Option<&Decimal>, account_percentage: Option<i8>) -> Self {
        own.and_then(Decimal::to_f64)
            .map(|percentage| Self((percentage * 100.0).round() as i64))
            .or_else(|| account_percentage.map(Self::from))
            .unwrap_or(Self::FULL)
    }

    /// The part of `amount` it owns.
    #[must_use]
    pub const fn of(self, amount: i64) -> i64 {
        if self.0 >= Self::FULL.0 {
            return amount;
        }

        let weighed = (amount.abs() * self.0 + 5_000) / 10_000;

        if amount < 0 { -weighed } else { weighed }
    }

    /// In percent.
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "at most 10,000")]
    pub fn percentage(self) -> f64 {
        self.0 as f64 / 100.0
    }
}

impl From<i8> for OwnershipShare {
    fn from(percentage: i8) -> Self {
        Self(i64::from(percentage) * 100)
    }
}
