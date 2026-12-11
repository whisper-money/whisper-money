//! "Start from scratch": `ImportWiper` and the `AccountPurger` it hard-deletes with.

use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, AccountBalance, Import, Transaction};

/// How many rows one delete statement takes.
const CHUNK: u64 = 1000;

/// Deletes the user's live manual accounts in the import's space, archived included, with every
/// movement and balance on them, before the import writes anything. A hard delete the user
/// confirmed, which undoing the import doesn't bring back.
pub async fn wipe(import: &Import) -> laravel::Result<Value> {
    let space = import
        .space_id
        .map_or_else(|| Account::space_id.is_null(), Account::for_space);
    let account_ids = Account::query()
        .filter(
            Account::user_id.eq(import.user_id)
                & space
                & Account::banking_connection_id.is_null()
                & Account::not_deleted(),
        )
        .pluck(Account::id)
        .await?;

    let wiped = json!({ "accounts": account_ids.len(), "transactions": purge(&account_ids).await? });
    tracing::info!(import_id = %import.id, user_id = %import.user_id, %wiped, "Full import wiped the manual accounts");

    Ok(wiped)
}

/// Hard-deletes the accounts with every movement (trashed ones included) and balance on them, a
/// chunk of rows per statement; the database cascades take care of labels, budget snapshots and
/// split parts. Returns the movements deleted.
pub async fn purge(account_ids: &[Uuid]) -> laravel::Result<u64> {
    if account_ids.is_empty() {
        return Ok(0);
    }

    let mut transactions = 0;
    loop {
        let deleted = Transaction::query()
            .filter(Transaction::account_id.is_in(account_ids.to_vec()))
            .limit(CHUNK)
            .delete()
            .await?;
        transactions += deleted;
        if deleted < CHUNK {
            break;
        }
    }
    while AccountBalance::query()
        .filter(AccountBalance::account_id.is_in(account_ids.to_vec()))
        .limit(CHUNK)
        .delete()
        .await?
        == CHUNK
    {}
    Account::query()
        .filter(Account::id.is_in(account_ids.to_vec()))
        .delete()
        .await?;

    Ok(transactions)
}
