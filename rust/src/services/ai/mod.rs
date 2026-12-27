//! The AI features (`App\Services\Ai`): the model client, the gates that decide who may use them,
//! and the rules learned from categorizations and their corrections.

pub mod backend;
pub mod catalog;
pub mod categorization;
pub mod client;
pub mod cohort_report;
pub mod evaluation;
pub mod gate;
pub mod gemini;
pub mod import_columns;
pub mod jev;
pub mod matcher;
pub mod override_handler;
pub mod recurring_kinds;
pub mod report_summarizer;
pub mod rule_learner;
pub mod rule_suggestions;
pub mod signals;
pub mod usage;
