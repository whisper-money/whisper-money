//! `OnboardingController::syncStatus`: whether the syncing step should keep waiting for the bank,
//! and what the bank handed over so far.

use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::enums::BankingConnectionStatus;
use crate::models::{Account, BankingConnection, User};
use crate::services::onboarding_summary;

/// A connection that already recorded an error never sets `last_synced_at` (a rate limit keeps it
/// `Active` and only stores the message), so it must not hold the user on the step forever: it is
/// reported as failed instead.
// @parity route:GET /onboarding/sync-status
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let unsynced = user
        .banking_connections()
        .filter(
            BankingConnection::status.is_in([BankingConnectionStatus::Active, BankingConnectionStatus::Error])
                & BankingConnection::last_synced_at.is_null(),
        )
        .get()
        .await?;

    let pending = unsynced
        .iter()
        .any(|connection| connection.status == BankingConnectionStatus::Active && connection.error_message.is_none());
    let connected_accounts: Vec<Uuid> = user
        .accounts()
        .filter(Account::banking_connection_id.is_not_null())
        .pluck(Account::id)
        .await?;

    Ok(Json(json!({
        "pending": pending,
        "failed": !pending && !unsynced.is_empty(),
        // The wait is the bank's, so the screen says whose it is.
        "bank": unsynced.first().map(|connection| connection.aspsp_name.clone()),
        "progress": onboarding_summary::ledger(&user, &connected_accounts).await?,
    })))
}
