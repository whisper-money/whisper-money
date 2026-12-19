//! The inactive readers' emails and the bank consent warning: `email:inactive-no-bank`,
//! `email:inactive-banked` and `email:connection-expiring` with their jobs and mails, the ported
//! PHP tests of each, and the cross-check against PHP over random users. One test binary rather
//! than four: CI links every binary twice, and the runner's disk is the limit.

mod support;

#[path = "inactive_emails/banked.rs"]
mod banked;
#[path = "inactive_emails/connection_expiring.rs"]
mod connection_expiring;
#[path = "inactive_emails/cross_check.rs"]
mod cross_check;
#[path = "inactive_emails/no_bank.rs"]
mod no_bank;
