//! The artisan commands the scheduler and support run, in one test binary: each integration test
//! file links a binary of its own, and CI builds them twice.

#[path = "../support/mod.rs"]
mod support;

mod demo_reset;
mod maintenance;
mod monthly_balances;
mod prune;
mod resend;
mod stuck_cohort;
mod updates;
mod usage_stats;
mod users;
