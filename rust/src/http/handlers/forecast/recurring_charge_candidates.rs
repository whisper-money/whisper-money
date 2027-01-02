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
    scope::owned_transaction(&user, space_id, &transaction).await?;

    Ok(Json(
        recurring_charge_candidates::present(&user, space_id, &transaction).await?,
    ))
}
