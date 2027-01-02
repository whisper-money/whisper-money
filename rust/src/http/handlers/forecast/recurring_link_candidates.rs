//! The payments the picker of a recurring charge's detail offers to add to it.

use laravel::prelude::*;
use serde_json::Value;

use super::recurring_charges::{charge, is_charge_key};
use crate::models::User;
use crate::services::forecast::recurring_link_candidates;

#[laravel::query]
pub struct CandidateSearch {
    #[default]
    search: String,
}

pub async fn index(
    Authenticated(mut user): Authenticated<User>,
    Params(key): Params<String>,
    Query(query): Query<CandidateSearch>,
) -> laravel::Result<Json<Value>> {
    if !is_charge_key(&key) {
        return Err(laravel::abort(404));
    }
    let space_id = user.active_space().await?.id;
    let charge = charge(&user, space_id, &key).await?;

    Ok(Json(
        recurring_link_candidates::present(&user, space_id, &charge, &query.search).await?,
    ))
}
