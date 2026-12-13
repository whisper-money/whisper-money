//! The widgets a user's agent writes (`App\Services\Widgets`): saving them, placing them on
//! dashboards, and what comes back when a change to one is refused.

pub mod definitions;
mod invalid;
pub mod state;

pub use invalid::{InvalidWidget, WidgetProblem};
