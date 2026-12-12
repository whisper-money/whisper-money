//! The dashboard page (`DashboardController`), "Hide" on its setup card
//! (`DashboardSetupDismissalController`), and `App\Http\Controllers\Api\DashboardAnalyticsController`
//! under `/api/dashboard`: the net worth, the balance evolutions and the spending figures.

pub mod balance_evolution;
mod input;
pub mod management;
pub mod net_worth;
pub mod placements;
pub mod setup_dismissal;
pub mod show;
pub mod spending;

pub use show::show;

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
    #[must_use]
    pub fn new(from: Option<String>, to: Option<String>) -> Self {
        Self { from, to }
    }

    /// `PeriodComparator::rules()`: both `required|date`.
    ///
    /// # Errors
    ///
    /// Fails, as a `422`, when either bound is missing or not a date.
    pub fn validated(&self) -> laravel::Result<(Date, Date)> {
        self.validated_with(|_| {})
    }

    /// [`validated`](Self::validated), with the caller's own checks of the other fields.
    ///
    /// # Errors
    ///
    /// Fails, as a `422`, when a bound or a check of the caller's fails.
    pub fn validated_with(&self, check: impl FnOnce(&mut RawInput)) -> laravel::Result<(Date, Date)> {
        let (from, to) = (self.from.clone().map(Value::String), self.to.clone().map(Value::String));
        let mut input = RawInput::default();
        let from = input.date("from", from.as_ref());
        let to = input.date("to", to.as_ref());
        check(&mut input);

        Ok(input.validated(from.zip(to))?)
    }
}
