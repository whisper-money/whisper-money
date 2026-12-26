use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

/// How often a credit card statement closes: once a month on the same day, or once a week on the
/// same weekday. Stored in `credit_card_details.statement_frequency`.
// @parity enum:App\Enums\StatementFrequency
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum StatementFrequency {
    #[default]
    Monthly,
    Weekly,
}

impl StatementFrequency {
    pub const ALL: [Self; 2] = [Self::Monthly, Self::Weekly];

    /// The longest a statement can take to be charged after it closes.
    #[must_use]
    pub const fn max_days_to_pay(self) -> i64 {
        match self {
            Self::Monthly => 45,
            Self::Weekly => 7,
        }
    }

    /// `date` moved `cycles` statements away (negative goes back). Months never overflow, so a
    /// closing on the 31st lands on the last day of short months.
    ///
    /// # Panics
    ///
    /// When the result falls outside the dates `Date` can hold.
    #[must_use]
    pub fn add_cycles(self, date: Date, cycles: i64) -> Date {
        let span = match self {
            Self::Monthly => cycles.months(),
            Self::Weekly => cycles.weeks(),
        };

        date.checked_add(span)
            .expect("a statement date stays within the supported range")
    }

    /// A first guess at how many statements separate `from` and `to`, close enough for a couple
    /// of correction steps to finish the job.
    #[must_use]
    pub fn approximate_cycles_between(self, from: Date, to: Date) -> i64 {
        match self {
            Self::Monthly => i64::from(to.year() - from.year()) * 12 + i64::from(to.month()) - i64::from(from.month()),
            Self::Weekly => i64::from((to - from).get_days()) / 7,
        }
    }
}
