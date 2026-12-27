//! The widgets a user's agent writes (`App\Services\Widgets`): saving them, placing them on
//! dashboards, and what comes back when a change to one is refused.

pub mod compiler;
pub mod data;
pub mod definitions;
pub mod endpoints;
pub mod gateway;
mod invalid;
pub mod manifest;
pub mod preview;
pub mod renderer;
pub mod sdk_reference;
pub mod state;
pub mod variables;

pub use invalid::{InvalidWidget, WidgetProblem};
