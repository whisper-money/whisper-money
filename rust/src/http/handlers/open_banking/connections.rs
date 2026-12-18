//! `ConnectionController`'s `index`, `sync` and `destroy`: the connections page in Settings, a
//! sync on demand and disconnecting.
//!
//! TODO(D3): `updateCredentials` needs the API-key providers' clients to check new credentials.

use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value};

use super::{authorized_request, owned};
use crate::actions::open_banking::{blocks_open_banking, disconnect_banking_connection, subscribe_redirect};
use crate::enums::{BankingConnectionStatus, BankingSyncTrigger};
use crate::http::redirects::back;
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection, User, php_date};
use crate::rules::{RawInput, trimmed_object};
use crate::support::php_value;

/// How often the scheduler runs `banking:sync` (`everySixHours()`), in hours.
pub const SCHEDULED_SYNC_EVERY_HOURS: i64 = 6;

/// The user's connections, newest first, each with what the page needs to tell its state: its
/// accounts, whether it waits for a mapping, whether it can be synced now, whether its bank is in
/// beta, and when the scheduler will next try it.
// @parity route:GET /settings/connections
// @parity inertia:settings/connections
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let connections = BankingConnection::query()
        .filter(BankingConnection::user_id.eq(user.id) & BankingConnection::not_deleted())
        .order_by(BankingConnection::created_at.desc())
        .get()
        .await?;
    // The wall clock, as PHP's scheduler reads it (`CronExpression` with `'now'`), not the app's.
    let next_scheduled_sync = next_scheduled_sync_at(Timestamp::now());

    let mut listed = Vec::with_capacity(connections.len());
    for connection in &connections {
        listed.push(listed_connection(connection, next_scheduled_sync).await?);
    }

    Ok(inertia::render(
        "settings/connections",
        props! { connections => listed },
    ))
}

/// A connection as the page lists it: the model with `accounts_count` and the flags PHP sets on it.
async fn listed_connection(connection: &BankingConnection, next_scheduled_sync: Timestamp) -> laravel::Result<Value> {
    let accounts_count = Account::query()
        .filter(Account::banking_connection_id.eq(connection.id) & Account::not_deleted())
        .count()
        .await?;
    // Carbon's `max()` with no backoff compares against now, which the next run is always past.
    let next_attempt = connection
        .rate_limited_until
        .map_or(next_scheduled_sync, |until| until.max(next_scheduled_sync));

    let mut listed = serde_json::to_value(connection)?;
    if let Some(fields) = listed.as_object_mut() {
        fields.insert("accounts_count".into(), accounts_count.into());
        fields.insert("has_pending_accounts".into(), connection.has_pending_accounts().into());
        fields.insert("can_sync_manually".into(), (!connection.is_rate_limited()).into());
        fields.insert("is_beta".into(), connection.is_beta().into());
        fields.insert("next_sync_attempt_at".into(), php_date::format(next_attempt).into());
    }

    Ok(listed)
}

/// When the scheduler next runs `banking:sync`: the next six-hour mark of the day in UTC, the
/// app's timezone. A rate-limit backoff is an hour while the sweep runs every six, so the backoff
/// alone would promise an attempt that never happens.
#[must_use]
pub fn next_scheduled_sync_at(now: Timestamp) -> Timestamp {
    let period = SCHEDULED_SYNC_EVERY_HOURS * 3600;
    let next = (now.as_second().div_euclid(period) + 1) * period;

    Timestamp::from_second(next).expect("the next six-hour mark is a time")
}

/// Syncs a connection now, unless the bank told us to back off or the connection isn't one that
/// syncs. An errored connection is retried whatever its backoff: the scheduler gave up on it, so
/// this is its only way back.
// @parity route:POST /settings/connections/{connection}/sync
pub async fn sync(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let mut connection: BankingConnection = request.model("connection").await?;
    owned(&user, &connection)?;
    if blocks_open_banking(&user, connection.provider).await? {
        return subscribe_redirect(&user).await;
    }

    if !connection.is_active() && connection.status != BankingConnectionStatus::Error {
        return Ok(back(&request)
            .with("error", "Connection is not active.")
            .into_response());
    }
    if connection.is_active() && connection.is_rate_limited() {
        let refusal = translate("Your bank limits how often we can fetch your data. We will retry automatically.");
        return Ok(back(&request).with("error", refusal).into_response());
    }

    update!(connection {
        status: BankingConnectionStatus::Active,
        error_message: None::<String>,
        consecutive_sync_failures: 0,
        rate_limited_until: None::<Timestamp>,
    })
    .await?;
    SyncBankingConnectionJob::queue_for(&connection, BankingSyncTrigger::Manual).await?;

    Ok(back(&request)
        .with("success", "Sync started. Transactions will be updated shortly.")
        .into_response())
}

/// `DestroyConnectionRequest`: `delete_accounts` `required|boolean`, and `confirmation`
/// `required_if:delete_accounts,true|nullable|string|in:delete all`.
///
/// `delete_accounts` being boolean, Laravel reads the `true` of `required_if` as a boolean and
/// compares loosely: any truthy value asks for the confirmation, a `"yes"` the boolean rule refuses
/// included.
// @parity form-request:App\Http\Requests\OpenBanking\DestroyConnectionRequest
fn validated_destroy(input: &Map<String, Value>) -> laravel::Result<bool> {
    let mut checks = RawInput::default();
    let delete_accounts = input.get("delete_accounts");
    let valid_flag = checks
        .required("delete_accounts", delete_accounts)
        .and_then(|value| checks.boolean("delete_accounts", value));

    match input.get("confirmation") {
        None | Some(Value::Null) => {
            if let Some(flag) = delete_accounts.filter(|flag| php_value::bool(flag)) {
                checks.reject(
                    "confirmation",
                    &format!(
                        "The confirmation field is required when delete accounts is {}.",
                        displayable(flag)
                    ),
                );
            }
        }
        Some(value) => {
            if !value.is_string() {
                checks.reject("confirmation", "The confirmation field must be a string.");
            }
            if value.as_str() != Some("delete all") {
                checks.reject("confirmation", "The selected confirmation is invalid.");
            }
        }
    }
    checks.validated(valid_flag)?;

    // `$request->boolean()`, which reads more than the rule accepts: `"true"`, `"on"`, `"yes"`.
    Ok(delete_accounts.is_some_and(crate::http::handlers::php_boolean))
}

/// A value as Laravel's messages write it: `true` and `false` for a boolean.
fn displayable(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Disconnects the connection, keeping its accounts as manual ones or deleting them.
// @parity route:DELETE /settings/connections/{connection}
pub async fn destroy(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let mut connection: BankingConnection = request.model("connection").await?;
    authorized_request(&user, &connection)?;
    let delete_accounts = validated_destroy(&trimmed_object(request.parse()?))?;

    disconnect_banking_connection(&mut connection, delete_accounts).await?;

    Ok(Redirect::to(laravel::url::to("/settings/connections")).with("success", "Banking connection disconnected."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_scheduled_sync_is_the_next_six_hour_mark() {
        let at = |text: &str| text.parse::<Timestamp>().unwrap();

        assert_eq!(
            next_scheduled_sync_at(at("2026-12-18T05:59:59Z")),
            at("2026-12-18T06:00:00Z")
        );
        assert_eq!(
            next_scheduled_sync_at(at("2026-12-18T06:00:00Z")),
            at("2026-12-18T12:00:00Z")
        );
        assert_eq!(
            next_scheduled_sync_at(at("2026-12-18T22:10:00Z")),
            at("2026-12-19T00:00:00Z")
        );
    }
}
