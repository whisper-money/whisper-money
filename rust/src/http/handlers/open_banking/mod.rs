//! `App\Http\Controllers\OpenBanking`: connecting a bank through Enable Banking, the
//! connections page and choosing which of a connection's accounts sync.
//!
//! TODO(D3, D4): the API-key providers' connect routes and the credentials update.

pub mod account_mapping;
pub mod authorization;
pub mod binance;
pub mod bitpanda;
pub mod callback;
pub mod coinbase;
pub mod connect;
pub mod connection_accounts;
pub mod connections;
pub mod indexa_capital;
pub mod institutions;
pub mod kraken;
pub mod wise;

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection, User};
use crate::rules::{RawInput, laravel_uuid};
use crate::services::banking::TransientFailure;

/// The `503` a request the provider failed to serve gets, with the message under `key`.
fn unavailable(key: &str) -> laravel::http::Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ key: TransientFailure::user_message() })),
    )
        .into_response()
}

/// A 403 for someone else's connection.
pub(super) fn owned(user: &User, connection: &BankingConnection) -> laravel::Result<()> {
    if connection.user_id != user.id {
        // PHP's bare `abort(403)`: no message.
        return Err(laravel::abort_with(403, ""));
    }

    Ok(())
}

/// The 403 of a form request whose `authorize()` refuses someone else's connection.
pub(super) fn authorized_request(user: &User, connection: &BankingConnection) -> laravel::Result<()> {
    if connection.user_id != user.id {
        return Err(laravel::abort_with(403, "This action is unauthorized."));
    }

    Ok(())
}

/// The user's accounts no connection feeds, archived ones included, with their bank.
async fn unconnected_accounts(user: &User) -> laravel::Result<Vec<Account>> {
    Account::query()
        .filter(Account::user_id.eq(user.id) & Account::banking_connection_id.is_null() & Account::not_deleted())
        .with(Account::bank)
        .get()
        .await
}

/// `nullable|uuid|exists`: one of the user's accounts, trashed ones included.
async fn existing_account(
    user: &User,
    checks: &mut RawInput,
    (field, name): (&str, &str),
    value: &Value,
) -> laravel::Result<Option<Uuid>> {
    // Laravel skips `exists` on a field that already failed a rule.
    let Some(id) = value.as_str().and_then(laravel_uuid) else {
        checks.reject(field, &format!("The {name} field must be a valid UUID."));
        return Ok(None);
    };
    if !owns_account(user, id).await? {
        checks.reject(field, &format!("The selected {name} is invalid."));
        return Ok(None);
    }

    Ok(Some(id))
}

/// `Rule::exists('accounts', 'id')->where('user_id', …)`: any row of theirs, trashed included.
async fn owns_account(user: &User, id: Uuid) -> laravel::Result<bool> {
    db::table("accounts")
        .filter(db::col("id").eq(id) & db::col("user_id").eq(user.id))
        .exists()
        .await
}

/// One of the user's live accounts: `$user->accounts()->find($id)`.
async fn users_account(user: &User, id: Uuid) -> laravel::Result<Option<Account>> {
    Account::query()
        .filter(Account::id.eq(id) & Account::user_id.eq(user.id) & Account::not_deleted())
        .first()
        .await
}
