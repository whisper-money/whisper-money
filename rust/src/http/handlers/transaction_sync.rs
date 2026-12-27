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

/// Newest day first, the latest change first within a day. `since` is bound as written, as PHP
/// binds it, so MySQL reads the client's ISO 8601 cursor (`…T10:00:00.123Z`) the same way.
// @parity route:GET /api/sync/transactions
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<SyncQuery>,
) -> laravel::Result<Json<Value>> {
    let mut rows = Transaction::query().filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted());
    if let Some(since) = query.since.and_then(bound) {
        rows = rows.filter(db::col("transactions.updated_at").gt(since));
    }

    let mut transactions = rows
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::updated_at.desc())
        .get()
        .await?;
    Transaction::load_labels(&mut transactions).await?;

    Ok(Json(json!({ "data": transactions })))
}

/// The value `where('updated_at', '>', $since)` binds: an array's first item, any other value as
/// text.
///
/// Unlike PHP: a blank `since=` reaches PHP as `null`, which `where()` refuses with a server error
/// (a PHP bug); the query string drops it here, so every row is sent.
fn bound(since: Value) -> Option<String> {
    match since {
        Value::Array(values) => values.into_iter().next().and_then(bound),
        Value::String(since) => Some(since),
        Value::Null => None,
        since => Some(since.to_string()),
    }
}
