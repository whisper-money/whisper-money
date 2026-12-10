//! `App\Http\Controllers\Sync\TransactionSyncController`: the user's transactions with their
//! labels, for the client's IndexedDB copy. `since` narrows them to the rows changed after it, for
//! a delta sync; deleted rows are never sent, so a client only learns of a deletion by syncing in
//! full.

use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};

#[laravel::query]
pub struct SyncQuery {
    since: Option<Value>,
}

/// Newest day first, the latest change first within a day. `since` is compared as written, as
/// PHP binds it: MySQL reads a date-time in it and drops a trailing `Z` or offset.
// @parity route:GET /api/sync/transactions
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<SyncQuery>,
) -> laravel::Result<Json<Value>> {
    let mut rows = Transaction::query().filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted());
    if let Some(since) = query.since {
        // `where('updated_at', '>', $since)` binds an array's first value, and refuses `null`
        // (a blank `since=`) with a server error.
        let since = match since {
            Value::Array(values) => values.into_iter().next().unwrap_or(Value::Null),
            since => since,
        };
        let since = match since {
            Value::String(since) => since,
            Value::Null => return Err(laravel::Error::msg("Illegal operator and value combination.")),
            since => since.to_string(),
        };
        rows = rows.filter(db::col("transactions.updated_at").gt(since));
    }

    let transactions = rows
        .with(Transaction::labels)
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::updated_at.desc())
        .get()
        .await?;

    Ok(Json(json!({ "data": transactions })))
}
