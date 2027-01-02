//! The recurring charges the picker of a transaction's menu offers to add it to.

use laravel::prelude::*;
use serde_json::Value;

use super::scope;
use crate::models::{Transaction, User};
use crate::services::forecast::recurring_charge_candidates;

pub async fn index(
    Authenticated(mut user): Authenticated<User>,
    transaction: Transaction,
) -> laravel::Result<Json<Value>> {
    let space_id = user.active_space().await?.id;
    // One of the user's other spaces is told apart: the list has its rows too.
    scope::owned_transaction(&user, transaction.space_id.unwrap_or(space_id), &transaction).await?;

    Ok(Json(
        recurring_charge_candidates::present(&user, space_id, &transaction).await?,
    ))
}
