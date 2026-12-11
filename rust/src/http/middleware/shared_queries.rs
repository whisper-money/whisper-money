//! The reads the shared Inertia props need from tables Rust has no models for yet, kept apart so
//! the tasks that port those models can swap each query for its model.

use laravel::str::Uuid;

use crate::enums::{AccountType, TransactionSource};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Transaction};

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
