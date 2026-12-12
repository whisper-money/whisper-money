//! `App\Services\Forecast\Backtest`: measures the forecast against what happened. Nothing in it
//! writes, and what it returns tells no user apart.

pub mod cohort;
pub mod observer;
pub mod report;
pub mod run;

use std::fmt;

use crate::support::money::number_format;

/// What a backtest observation compares (`BacktestSeries`). Balances are month closes; category
/// figures are what one row moved in one month.
pub mod series {
    pub const ACCOUNT: &str = "Liquid account close · forecast";
    pub const ACCOUNT_FLAT: &str = "Liquid account close · flat balance";
    pub const ACCOUNT_NET_FLOW: &str = "Liquid account close · 3-month average net flow";
    pub const TOTAL: &str = "All-accounts total · forecast";
    pub const TOTAL_FLAT: &str = "All-accounts total · flat balance";
    pub const TOTAL_NET_FLOW: &str = "All-accounts total · 3-month average net flow";
    pub const INCOME_CATEGORY: &str = "Income · per category and month";
    pub const EXPENSE_CATEGORY: &str = "Spend · per category and month";
    pub const INCOME_MONTH: &str = "Income · account total per month";
    pub const EXPENSE_MONTH: &str = "Spend · account total per month";

    /// The balance series, in the order they are reported.
    pub const BALANCES: [&str; 6] = [
        ACCOUNT,
        ACCOUNT_FLAT,
        ACCOUNT_NET_FLOW,
        TOTAL,
        TOTAL_FLAT,
        TOTAL_NET_FLOW,
    ];

    /// The flow series, in the order they are reported.
    pub const FLOWS: [&str; 4] = [INCOME_CATEGORY, EXPENSE_CATEGORY, INCOME_MONTH, EXPENSE_MONTH];
}

/// Thrown when the forecast backtest, which only reads, is about to run a statement that is not a
/// read (`BacktestWriteRefused`).
#[derive(Debug)]
pub struct WriteRefused(String);

impl WriteRefused {
    #[must_use]
    pub fn for_statement(statement: &str) -> Self {
        let verb = statement
            .trim_start()
            .split([' ', '\n', '\t', '('])
            .next()
            .unwrap_or_default()
            .to_lowercase();

        Self(format!(
            "forecast:backtest only reads: a {verb} statement was stopped before it ran."
        ))
    }
}

impl fmt::Display for WriteRefused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for WriteRefused {}

/// One figure the forecast (or a baseline) gave at a cut-off next to what really happened, with
/// nothing that tells whose it is (`BacktestObservation`).
#[derive(Clone, Debug)]
pub struct Observation {
    pub series: &'static str,
    pub horizon: i32,
    pub forecast: i64,
    pub actual: i64,
    /// The forecast's band around it, when it has one.
    pub band: Option<i64>,
    /// Below this (in absolute value) a figure is too small for a percentage.
    pub floor: i64,
}

impl Observation {
    #[must_use]
    pub fn is_inside_band(&self) -> bool {
        (self.actual - self.forecast).abs() <= self.band.unwrap_or(0)
    }

    /// The error as a share of what really happened, or `None` when that is too small to divide by.
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "minor units are far below 2^53")]
    pub fn absolute_percent_error(&self) -> Option<f64> {
        (self.actual.abs() >= self.floor).then(|| (self.actual - self.forecast).abs() as f64 / self.actual.abs() as f64)
    }

    /// The error as a share of the forecast, the width a band would need to reach the actual, or
    /// `None` when the forecast is too small for it.
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "minor units are far below 2^53")]
    pub fn error_over_forecast(&self) -> Option<f64> {
        (self.forecast.abs() >= self.floor)
            .then(|| (self.actual - self.forecast).abs() as f64 / self.forecast.abs() as f64)
    }

    /// What really happened over what was forecast, or `None` when the forecast is not a clear
    /// positive figure.
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "minor units are far below 2^53")]
    pub fn actual_over_forecast(&self) -> Option<f64> {
        (self.forecast >= self.floor).then(|| self.actual as f64 / self.forecast as f64)
    }
}

/// A share as the report prints it: `9.4 %`, or `–` when there is none.
#[must_use]
pub fn percent(value: Option<f64>) -> String {
    value.map_or_else(
        || "–".to_owned(),
        |value| format!("{} %", number_format(value * 100.0, 1)),
    )
}

/// A ratio as the report prints it: `1.10`, or `–` when there is none.
#[must_use]
pub fn ratio(value: Option<f64>) -> String {
    value.map_or_else(|| "–".to_owned(), |value| number_format(value, 2))
}
