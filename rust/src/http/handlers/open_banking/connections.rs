//! `ConnectionController`'s `index`, `sync`, `updateCredentials` and `destroy`: the connections
//! page in Settings, a sync on demand, new credentials for an API-key connection and disconnecting.

use std::collections::HashMap;

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use super::connect::validated_credentials;
use super::{authorized_request, owned};
use crate::actions::open_banking::{blocks_open_banking, disconnect_banking_connection, subscribe_redirect};
use crate::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use crate::http::redirects::back;
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection, User, model_date};
use crate::rules::{RawInput, trimmed_object};
use crate::services::banking::BankingError;
use crate::services::banking::binance::BinanceClient;
use crate::services::banking::bitpanda::BitpandaClient;
use crate::services::banking::coinbase::CoinbaseClient;
use crate::services::banking::indexa_capital::IndexaCapitalClient;
use crate::services::banking::interactive_brokers::InteractiveBrokersClient;
use crate::services::banking::kraken::KrakenClient;
use crate::services::banking::wise::WiseClient;
use crate::support::loose_casts;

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
    #[expect(clippy::disallowed_methods, reason = "the scheduler runs on the wall clock")]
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
        let reason = connection.required_action_reason();
        fields.insert("requires_action".into(), reason.is_some().into());
        fields.insert("action_reason".into(), json!(reason));
        fields.insert(
            "required_action".into(),
            json!(reason.map(|_| connection.user_action())),
        );
        fields.insert("next_sync_attempt_at".into(), model_date::format(next_attempt).into());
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

/// Replaces an API-key connection's credentials once the provider accepts them
/// (`UpdateConnectionCredentialsRequest` checks them first: the owner only, the provider's rules),
/// clears its failures and syncs it. New credentials may belong to another account at the
/// provider, so its ledger is walked again from the start.
// @parity route:PATCH /settings/connections/{connection}/credentials
// @parity form-request:App\Http\Requests\OpenBanking\UpdateConnectionCredentialsRequest
pub async fn update_credentials(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Response> {
    let mut connection: BankingConnection = request.model("connection").await?;
    authorized_request(&user, &connection)?;
    let credentials = validated_credentials(connection.provider, &trimmed_object(request.parse()?))?;
    if blocks_open_banking(&user, connection.provider).await? {
        return subscribe_redirect(&user).await;
    }

    if let Err(refusal) = provider_accepts(&connection, &credentials).await? {
        return Ok(back(&request)
            .with_errors(InvalidInput::new().with("credentials", refusal))
            .into_response());
    }

    let column = |name: &str| {
        connection
            .provider
            .credential_fields()
            .iter()
            .find(|field| field.column == name)
            .and_then(|field| credentials.get(field.input).cloned())
    };
    let (api_token, api_secret) = (column("api_token"), column("api_secret"));
    db::transaction(async |_| {
        // A sync may have parked the connection while the provider checked them.
        connection.refresh_locked().await?;
        let mut changes = connection
            .update()
            .status(BankingConnectionStatus::Active)
            .error_message(None::<String>)
            .consecutive_sync_failures(0)
            .ledger_synced_until(None::<Timestamp>);
        if let Some(token) = &api_token {
            changes = changes.api_token(Some(token.as_str()));
        }
        if let Some(secret) = &api_secret {
            changes = changes.api_secret(Some(secret.as_str()));
        }
        changes.await?;

        Ok(())
    })
    .await?;
    SyncBankingConnectionJob::queue_for(&connection, BankingSyncTrigger::CredentialsUpdated).await?;

    Ok(back(&request)
        .with("success", translate("Credentials updated. Sync started."))
        .into_response())
}

/// One cheap authenticated call to the provider with the new credentials: `Ok(Err(why))` when they
/// don't work, or the provider takes none.
async fn provider_accepts(
    connection: &BankingConnection,
    credentials: &HashMap<&'static str, String>,
) -> laravel::Result<Result<(), String>> {
    let credential = |input: &str| credentials.get(input).cloned().unwrap_or_default();
    let checked = match connection.provider {
        BankingProvider::IndexaCapital => IndexaCapitalClient::new(credential("api_token")).user().await.map(drop),
        BankingProvider::Wise => WiseClient::new(credential("api_token")).profiles().await.map(drop),
        BankingProvider::Bitpanda => BitpandaClient::new(credential("api_key"))
            .crypto_wallets()
            .await
            .map(drop),
        BankingProvider::Binance => BinanceClient::new(credential("api_key"), credential("api_secret"))
            .account()
            .await
            .map(drop),
        BankingProvider::Coinbase => CoinbaseClient::new(credential("api_key_name"), credential("private_key"))
            .accounts(None, 1)
            .await
            .map(drop),
        BankingProvider::Kraken => {
            KrakenClient::new(credential("api_key"), credential("api_secret"))
                .verify_permissions()
                .await
        }
        BankingProvider::InteractiveBrokers => {
            InteractiveBrokersClient::new(credential("token"), credential("query_id"))
                .fetch_statement()
                .await
                .map(drop)
        }
        BankingProvider::EnableBanking => return Ok(Err("Unsupported provider for credential update.".to_owned())),
    };

    Ok(checked.map_err(|error| {
        // An `InvalidArgumentException`'s message is the user's to read.
        if let BankingError::MissingPermission(message) = error {
            return message;
        }
        tracing::warn!(
            connection_id = %connection.id,
            provider = json!(connection.provider).as_str(),
            error = %error,
            "Credential validation failed during update"
        );
        translate("Invalid credentials. Please check and try again.")
    }))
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
            if let Some(flag) = delete_accounts.filter(|flag| loose_casts::bool(flag)) {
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
    Ok(delete_accounts.is_some_and(crate::http::handlers::boolean_input))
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
