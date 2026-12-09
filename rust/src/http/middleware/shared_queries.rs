//! The reads the shared Inertia props need from tables Rust has no models for yet, kept apart so
//! the tasks that port those models can swap each query for its model.

use laravel::db::{self, col};
use laravel::str::Uuid;
use serde::Serialize;

use crate::enums::{AccountType, TransactionSource};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Transaction};

/// A banking connection as the frontend's `bankingConnections` lists it.
///
/// Read from the table rather than as `BankingConnection` models, as the PHP app selects only
/// these columns: loading the model would decrypt every connection's credentials on every page.
#[derive(db::FromRow, Serialize)]
pub struct BankingConnectionSummary {
    pub id: Uuid,
    pub aspsp_name: String,
    pub provider: String,
    pub status: String,
}

/// Every banking connection of the user that isn't deleted, in the table's order.
pub async fn banking_connections(user_id: Uuid) -> laravel::Result<Vec<BankingConnectionSummary>> {
    db::table("banking_connections")
        .select(["id", "aspsp_name", "provider", "status"])
        .filter(col("user_id").eq(user_id) & col("deleted_at").is_null())
        .get()
        .await
}

/// How far back the share of hand-entered transactions is measured (`User::MANUAL_ENTRY_WINDOW_DAYS`).
const MANUAL_ENTRY_WINDOW_DAYS: i64 = 30;

/// Whether at least a quarter of the transactions the user added in the last 30 days were typed by
/// hand: `User::addsTransactionsByHand`.
pub async fn adds_transactions_by_hand(user_id: Uuid) -> laravel::Result<bool> {
    let since = laravel::now().timestamp() - laravel::time::SignedDuration::from_hours(24 * MANUAL_ENTRY_WINDOW_DAYS);
    let recent = || {
        Transaction::query()
            .filter(Transaction::user_id.eq(user_id) & Transaction::not_deleted() & Transaction::created_at.ge(since))
    };
    let total = recent().count().await?;
    let manual = recent()
        .filter(Transaction::source.eq(TransactionSource::ManuallyCreated))
        .count()
        .await?;

    Ok(total > 0 && manual * 4 >= total)
}

/// Whether the user has an open account that keeps a transaction ledger.
pub async fn has_ledger_account(user_id: Uuid) -> laravel::Result<bool> {
    Account::query()
        .filter(
            Account::user_id.eq(user_id)
                & Account::not_deleted()
                & Account::not_archived()
                & Account::r#type.is_in(AccountType::WITH_TRANSACTION_LEDGER),
        )
        .exists()
        .await
}
