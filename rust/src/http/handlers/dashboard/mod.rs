//! `App\Http\Controllers\Api\DashboardAnalyticsController`, under `/api/dashboard`: the net worth
//! and the balance evolutions.
//!
//! Not ported here: `monthly-spending` and `top-categories`, which come with the dashboard (C1).

pub mod balance_evolution;
pub mod net_worth;

use laravel::time::civil::Date;
use serde_json::Value;

use crate::rules::RawInput;

/// The `from`/`to` range every action takes, as the query string holds it.
#[laravel::query]
pub struct Range {
    from: Option<String>,
    to: Option<String>,
}

impl Range {
    /// `PeriodComparator::rules()`: both `required|date`.
    ///
    /// # Errors
    ///
    /// Fails, as a `422`, when either bound is missing or not a date.
    pub fn validated(&self) -> laravel::Result<(Date, Date)> {
        let (from, to) = (self.from.clone().map(Value::String), self.to.clone().map(Value::String));
        let mut input = RawInput::default();
        let from = input.date("from", from.as_ref());
        let to = input.date("to", to.as_ref());

        Ok(input.validated(from.zip(to))?)
    }
}
