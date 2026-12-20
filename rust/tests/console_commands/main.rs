//! The artisan commands the scheduler and support run, in one test binary: each integration test
//! file links a binary of its own, and CI builds them twice.

mod maintenance;
mod monthly_balances;
mod prune;
mod usage_stats;
