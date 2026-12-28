//! Console commands, mails, notifications, the queue and the schedule. See "Tests and checks" in
//! README.md.

// A test may read the real clock and environment (rust/clippy.toml is about the app).
#![allow(clippy::disallowed_methods)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../agent_db_parity.rs"]
mod agent_db_parity;
#[path = "../bank_reconnect.rs"]
mod bank_reconnect;
#[path = "../bank_reconnect_parity.rs"]
mod bank_reconnect_parity;
#[path = "../billing_emails_parity.rs"]
mod billing_emails_parity;
#[path = "../console_commands/mod.rs"]
mod console_commands;
#[path = "../documentation.rs"]
mod documentation;
#[path = "../documentation_parity.rs"]
mod documentation_parity;
#[path = "../drip_commands.rs"]
mod drip_commands;
#[path = "../drip_emails.rs"]
mod drip_emails;
#[path = "../drip_parity.rs"]
mod drip_parity;
#[path = "../dunning_parity.rs"]
mod dunning_parity;
#[path = "../email_verification.rs"]
mod email_verification;
#[path = "../inactive_emails.rs"]
mod inactive_emails;
#[path = "../mail.rs"]
mod mail;
#[path = "../marketing.rs"]
mod marketing;
#[path = "../notification_center.rs"]
mod notification_center;
#[path = "../queue.rs"]
mod queue;
#[path = "../rate_limiter.rs"]
mod rate_limiter;
#[path = "../schedule.rs"]
mod schedule;
#[path = "../stripe_commands_parity.rs"]
mod stripe_commands_parity;
#[path = "../wayfinder.rs"]
mod wayfinder;
