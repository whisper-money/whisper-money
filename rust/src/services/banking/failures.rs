//! `App\Console\Commands\Concerns\QueriesBankFailures`: which Enable Banking connections are the
//! bank's fault, for the commands that write to their owners about it. Each is a condition on
//! `banking_connections`.

use laravel::db::Condition;

use crate::enums::{BankingConnectionStatus, BankingProvider};
use crate::models::BankingConnection;
use crate::models::concerns::SoftDeletes;
use crate::support::php_str;

/// How many distinct people must have hit the bank before its failure can be called the bank's.
/// One user cancelling twice at their bank leaves the same trace as a broken connector.
pub const MIN_AFFECTED_USERS: u64 = 2;

/// Every connection made through Enable Banking, deleted or not: the only provider where a bank
/// can break for everyone at once, since the rest are API keys we hold per user.
#[must_use]
pub fn through_enable_banking() -> Condition {
    BankingConnection::provider.eq(BankingProvider::EnableBanking)
}

/// Every Enable Banking connection to the bank the operator named, deleted or not.
#[must_use]
pub fn to_bank(aspsp: &str, country: Option<&str>) -> Condition {
    let named = through_enable_banking() & BankingConnection::aspsp_name.eq(aspsp);

    match country {
        Some(country) => named & BankingConnection::aspsp_country.eq(country),
        None => named,
    }
}

/// Attempts the bank itself sent back as an error.
///
/// A soft-deleted `pending` row is the fingerprint: the authorization callback's error is the only
/// path that deletes a connection while it is still pending, and a manual disconnect sets Revoked
/// before deleting. A `pending` row that is *not* deleted means the user simply never came back
/// from the bank, which is not something to apologise for.
#[must_use]
pub fn failed_authorizations(to_bank: Condition) -> Condition {
    to_bank
        & BankingConnection::deleted_at.is_not_null()
        & BankingConnection::status.eq(BankingConnectionStatus::Pending)
}

/// The connections an outage at the bank actually explains: the ones the scheduler will keep
/// retrying, a rate-limit backoff or not.
///
/// This is what keeps a claim about the bank honest. An expired, revoked or retry-capped connection
/// is stuck for its own reason and its owner does have to reconnect, and nothing syncs the ones of a
/// deleted account, so they read as permanently down.
#[must_use]
pub fn explained_by_an_outage(to_bank: Condition) -> Condition {
    to_bank
        & BankingConnection::not_deleted()
        & BankingConnection::owner_exists()
        & BankingConnection::retried_with_valid_consent()
}

/// The ledger key for one bank, stable across re-runs.
#[must_use]
pub fn bank_identifier(bank_name: &str, country: &str) -> String {
    php_str::slug(&format!("{bank_name}-{country}"))
}
