//! The cash-flow forecast (`App\Services\Forecast`): the engine that expands forecast lines into
//! dated occurrences and projects each account's balance day by day, the warnings read from that
//! projection, and the balance trend of an account with only a balance history.
//!
//! The page, the writes and the alerts come with the next parts of the forecast's port (C7–C10).

pub mod accounts;
pub mod alerts;
pub mod calendar;
pub mod occurrences;
pub mod projector;
pub mod trend;
