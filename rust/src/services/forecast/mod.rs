//! The cash-flow forecast (`App\Services\Forecast`): the engine that expands forecast lines into
//! dated occurrences and projects each account's balance day by day, the warnings read from that
//! projection, and the balance trend of an account with only a balance history.
//!
//! The page, the writes and the alerts come with the next parts of the forecast's port (C7–C10).

use laravel::time::civil::Date;

use crate::services::forecast::calendar::{month_key, month_start};

pub mod accounts;
pub mod alerts;
pub mod calendar;
pub mod estimates;
pub mod history;
pub mod occurrences;
pub mod plan;
pub mod projector;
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
