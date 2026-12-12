//! `App\Services\Transactions\TransactionWriter` and `TransactionLabeler`, the writes the
//! transactions page and the public API share.

use laravel::prelude::*;
use laravel::str::Uuid;

use crate::events::TransactionDeleted;
use crate::jobs::ReassignTransactionsToBudgets;
use crate::models::Transaction;
use crate::models::concerns::SoftDeletes;
use crate::services::manual_balance::{self, BalanceContribution};

/// Soft-deletes the transaction, taking it back off a manual account's balance when asked: what
/// `TransactionWriter::delete` does. Returns whether a balance moved. A part of a split is the
/// caller's to refuse.
///
/// # Errors
///
/// Fails when the balances or the row can't be written.
pub async fn delete(mut transaction: Transaction, update_balance: bool) -> laravel::Result<bool> {
    let balance_updated =
        update_balance && manual_balance::reverse_deleted(&BalanceContribution::from(&transaction)).await?;

    let deleted_at = laravel::now().timestamp();
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .deleted_at(deleted_at)
        .await?;
    transaction.deleted_at = Some(deleted_at);
    TransactionDeleted { transaction }.dispatch().await?;

    Ok(balance_updated)
}

/// Makes `label_ids` the transaction's only labels, then re-derives the budgets tracking it by
/// label, silently: relabelling isn't new spending (`TransactionLabeler::replace`). The labels
/// arrive checked to be the caller's and assignable.
///
/// # Errors
///
/// Fails when the links can't be written or the job can't be queued.
pub async fn replace_labels(transaction: &Transaction, label_ids: Vec<Uuid>) -> laravel::Result<()> {
    transaction.sync_labels(label_ids).await?;
    ReassignTransactionsToBudgets {
        transaction_ids: vec![transaction.id],
        notify: false,
    }
    .dispatch()
    .await?;

    Ok(())
}

/// The live row with this id, for a write to answer with.
///
/// # Errors
///
/// Fails with a `404` when the row is gone, or when it can't be read.
pub async fn reload(id: Uuid) -> laravel::Result<Transaction> {
    Transaction::query()
        .filter(Transaction::id.eq(id) & Transaction::not_deleted())
        .first()
        .await?
        .or_abort(404)
}
