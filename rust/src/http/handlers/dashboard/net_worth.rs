//! The dashboard's net worth: the total against the previous period, and the chart's evolution.

use laravel::prelude::*;
use serde_json::Value;

use super::validated_period;
use crate::http::handlers::api_v1::input::ApiInput;
use crate::models::User;
use crate::services::net_worth;

/// The net worth at the end of the period and of the previous one, in the user's currency.
// @parity route:GET /api/dashboard/net-worth
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let period = validated_period(&ApiInput::query(&request), |_| {})?;

    Ok(Json(net_worth::totals(&user, period).await?))
}

/// Every account's balance at the end of each month of the range, `null` where it has no figure.
// @parity route:GET /api/dashboard/net-worth-evolution
pub async fn monthly(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let period = validated_period(&ApiInput::query(&request), |_| {})?;

    Ok(Json(net_worth::evolution(&user, period, false, true).await?))
}

/// As [`monthly`], a point a day.
// @parity route:GET /api/dashboard/net-worth-daily-evolution
pub async fn daily(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let period = validated_period(&ApiInput::query(&request), |_| {})?;

    Ok(Json(net_worth::evolution(&user, period, true, true).await?))
}
