//! `ImportUndoer`: takes an import's rows back out of the user's data.

use std::collections::HashSet;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::json;

use super::wiper;
use crate::enums::{CategorySource, ImportStatus};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountBalance, Bank, Category, Import, Transaction};

/// Deletes the movements and balances the import wrote, the accounts it created (with whatever
/// was added to them since) unless one has been connected to a bank, and the categories and banks
/// it created that nothing else uses; then the import is back to how it ended, marked undone.
pub async fn undo(import: &mut Import) -> laravel::Result<()> {
    let mut transactions =
        wiper::delete_in_chunks(|| Transaction::query().filter(Transaction::import_id.eq(import.id))).await?;
    let balances =
        wiper::delete_in_chunks(|| AccountBalance::query().filter(AccountBalance::import_id.eq(import.id))).await?;

    let (connected, manual): (Vec<Account>, Vec<Account>) = Account::query()
        .filter(Account::import_id.eq(import.id))
        .get()
        .await?
        .into_iter()
        .partition(Account::is_connected);
    let ids = |accounts: &[Account]| accounts.iter().map(|account| account.id).collect::<Vec<Uuid>>();
    transactions += wiper::purge(&ids(&manual)).await?;

    // Kept, and no longer counted as the import's.
    if !connected.is_empty() {
        Account::query()
            .filter(Account::id.is_in(ids(&connected)))
            .update()
            .import_id(None::<Uuid>)
            .await?;
    }

    let categories = delete_created_categories(import).await?;
    let banks = delete_created_banks(import).await?;

    // To the second, as PHP writes it: MySQL would round the fraction instead.
    let now = Timestamp::from_second(laravel::now().timestamp().as_second())?;
    let status = previous_status(import);
    let undone = import
        .transition([ImportStatus::Undoing], status, |update| update.undone_at(Some(now)))
        .await?;
    if !undone {
        return Ok(());
    }

    super::log!(
        info,
        import,
        transactions,
        balances,
        accounts_deleted = manual.len(),
        accounts_kept_connected = connected.len(),
        categories,
        banks_deleted = banks,
        duration_seconds = requested_seconds_ago(import),
        "Full import undone"
    );

    Ok(())
}

/// An undo that broke off: the import goes back to how it was, so it can be undone again, and why
/// it broke off stays with it for whoever investigates; the client only learns that it did.
pub async fn give_back(import: &mut Import, reason: String) -> laravel::Result<()> {
    let status = previous_status(import);
    if !import
        .transition([ImportStatus::Undoing], status, |update| update)
        .await?
    {
        return Ok(());
    }
    import
        .record_stats(json!({ "undo": { "failed": true, "error": reason } }))
        .await
}

/// What the import was before the undo claimed it, which a broken-off undo puts back too.
#[must_use]
pub fn previous_status(import: &Import) -> ImportStatus {
    import
        .stats
        .as_ref()
        .and_then(|stats| serde_json::from_value(stats["undo"]["previous_status"].clone()).ok())
        .unwrap_or(ImportStatus::Completed)
}

/// Deletes the categories the import created, each tree from its top, leaving the movements the
/// user filed into them since free to be categorized again.
async fn delete_created_categories(import: &Import) -> laravel::Result<usize> {
    let created = Category::query()
        .filter(Category::import_id.eq(import.id) & Category::not_deleted())
        .get()
        .await?;
    let created_ids: HashSet<Uuid> = created.iter().map(|category| category.id).collect();

    for root in created
        .iter()
        .filter(|category| category.parent_id.is_none_or(|parent| !created_ids.contains(&parent)))
    {
        let mut subtree = vec![root.id];
        subtree.extend(root.descendant_ids().await?);
        Transaction::query()
            .filter(
                Transaction::user_id.eq(root.user_id)
                    & Transaction::category_id.is_in(subtree)
                    & Transaction::not_deleted(),
            )
            .update()
            .category_source(None::<CategorySource>)
            .await?;
        root.delete_subtree().await?;
    }

    Ok(created.len())
}

/// Deletes the banks the import created that no account uses, in one statement so no account can
/// be put in one between the check and the delete; the rest stay, no longer the import's.
async fn delete_created_banks(import: &Import) -> laravel::Result<u64> {
    let deleted = Bank::query()
        .filter(
            Bank::import_id.eq(import.id)
                & db::raw!("not exists (select 1 from accounts where accounts.bank_id = banks.id)"),
        )
        .delete()
        .await?;
    Bank::query()
        .filter(Bank::import_id.eq(import.id))
        .update()
        .import_id(None::<Uuid>)
        .await?;

    Ok(deleted)
}

/// How long the undo took since Settings asked for it.
fn requested_seconds_ago(import: &Import) -> Option<i64> {
    let requested_at: Timestamp = import.stats.as_ref()?["undo"]["requested_at"].as_str()?.parse().ok()?;

    Some(laravel::now().timestamp().as_second() - requested_at.as_second())
}
