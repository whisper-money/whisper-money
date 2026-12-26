//! `App\Http\Controllers\SecondOfferController`: the row a free user meets on the transactions list once
//! they have categorized a few movements by hand.

use laravel::http::StatusCode;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Transaction, User};

/// What the offer argues with: how many of the user's movements still have no category, and the three
/// latest. Asked only when the row is about to appear, so no other request pays for the queries.
// @parity route:GET /subscribe/second-offer/backlog
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    if !user.is_eligible_for_second_offer().await? {
        return Err(laravel::abort(404));
    }

    let uncategorized = || user.transactions().filter(Transaction::pending_ai_categorization());
    let count = uncategorized().count().await?;
    let recent: Vec<Transaction> = uncategorized()
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::created_at.desc())
        .limit(3)
        .get()
        .await?;

    Ok(Json(json!({
        "count": count,
        "recent": recent
            .iter()
            .map(|transaction| json!({
                "id": transaction.id,
                "description": transaction.description,
                "amount": transaction.amount,
                "currency_code": transaction.currency_code,
            }))
            .collect::<Vec<_>>(),
    })))
}

/// Records that the offer was shown, stamped by the row as it paints, so a prop resolved for a page that
/// never did doesn't use it up.
// @parity route:POST /subscribe/second-offer/shown
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<StatusCode> {
    user.mark_second_offer_shown().await?;

    Ok(StatusCode::NO_CONTENT)
}
