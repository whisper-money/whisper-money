//! The widgets a user's agent writes (`App\Services\Widgets`): saving them, placing them on
//! dashboards, and what comes back when a change to one is refused.

pub mod compiler;
pub mod definitions;
pub mod endpoints;
mod invalid;
pub mod manifest;
pub mod state;

pub use invalid::{InvalidWidget, WidgetProblem};
