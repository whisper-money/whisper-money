//! "Start from scratch": `ImportWiper` and the `AccountPurger` it hard-deletes with.

use laravel::db;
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
    super::log!(info, import, accounts = %wiped["accounts"], transactions = %wiped["transactions"], "Full import wiped the manual accounts");

    Ok(wiped)
}

/// Hard-deletes the accounts with every movement (trashed ones included) and balance on them, a
/// chunk of rows per statement; the database cascades take care of labels, budget snapshots and
/// split parts. Returns the movements deleted.
pub async fn purge(account_ids: &[Uuid]) -> laravel::Result<u64> {
    if account_ids.is_empty() {
        return Ok(0);
    }

    let transactions =
        delete_in_chunks(|| Transaction::query().filter(Transaction::account_id.is_in(account_ids.to_vec()))).await?;
    delete_in_chunks(|| AccountBalance::query().filter(AccountBalance::account_id.is_in(account_ids.to_vec()))).await?;
    Account::query()
        .filter(Account::id.is_in(account_ids.to_vec()))
        .delete()
        .await?;

    Ok(transactions)
}

/// Hard-deletes what the query matches, trashed rows included, a chunk of rows per statement so
/// no single one locks a large import's worth of rows: `AccountPurger::deleteInChunks`.
pub async fn delete_in_chunks<M: laravel::model::Model>(query: impl Fn() -> db::Builder<M>) -> laravel::Result<u64> {
    let mut deleted = 0;
    loop {
        let chunk = query().limit(CHUNK).delete().await?;
        deleted += chunk;
        if chunk < CHUNK {
            return Ok(deleted);
        }
    }
}
