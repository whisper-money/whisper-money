//! The cash-flow forecast: the engine that expands forecast lines into dated occurrences and
//! projects each account's balance day by day, the warnings read from that projection, and the
//! balance trend of an account with only a balance history.

use laravel::time::civil::Date;

use crate::services::forecast::calendar::{month_key, month_start};

pub mod accounts;
pub mod alert_notifier;
pub mod alert_service;
pub mod alerts;
pub mod all_accounts;
pub mod audience;
pub mod backtest;
pub mod calendar;
pub mod context;
pub mod dashboard_alert;
pub mod drift;
pub mod edit_window;
pub mod estimates;
pub mod history;
pub mod item_writer;
pub mod line_writer;
pub mod match_rules;
pub mod matcher;
pub mod occurrences;
pub mod past;
pub mod plan;
pub mod presenter;
pub mod projector;
pub mod recurring;
pub mod recurring_charge_candidates;
pub mod recurring_created;
pub mod recurring_link_candidates;
pub mod recurring_links;
pub mod recurring_matcher;
mod recurring_name;
pub mod refresh;
pub mod rest_of_month;
pub mod review;
pub mod review_confirmation;
pub mod rows;
pub mod simulation;
pub mod simulation_verdict;
pub mod snapshots;
pub mod spike_answers;
pub mod spike_detector;
pub mod start_over;
pub mod suggestions;
pub mod timing;
pub mod transfers;
pub mod trend;

/// The complete months before the start a median is taken over.
const MEDIAN_MONTHS: i32 = 3;

/// The last `MEDIAN_MONTHS` complete months before `start`, oldest first, from `first`'s month on.
fn past_months_since(start: Date, first: Date) -> Vec<String> {
    let first = month_key(first);

    (-MEDIAN_MONTHS..0)
        .map(|offset| month_key(month_start(start, offset)))
        .filter(|month| *month >= first)
        .collect()
}

/// The median, rounded half away from zero: the middle value, or the mean of the two middle ones; 0
/// for no values.
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "two minor-unit amounts averaged, far below 2^52"
)]
pub fn median_of(mut values: Vec<i64>) -> i64 {
    if values.is_empty() {
        return 0;
    }

    values.sort_unstable();
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        crate::support::money::round_half_away((values[middle - 1] + values[middle]) as f64 / 2.0) as i64
    }
}

/// An enum's value as it is stored and sent.
pub(crate) fn enum_value<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
