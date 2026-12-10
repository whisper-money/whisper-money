//! The dashboard's net worth: the total against the previous period, and the chart's evolution.

use laravel::prelude::*;
use serde_json::Value;

use super::Range;
use crate::models::User;
use crate::services::net_worth;
use crate::services::period::Period;

/// The net worth at the end of the period and of the previous one, in the user's currency.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/net-worth partial
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (from, to) = range.validated()?;

    Ok(Json(net_worth::totals(&user, Period::new(from, to)).await?))
}

/// Every account's balance at the end of each month of the range, `null` where it has no figure.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/net-worth-evolution partial
pub async fn monthly(
    Authenticated(user): Authenticated<User>,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (from, to) = range.validated()?;

    Ok(Json(net_worth::evolution(&user, from, to, false, true).await?))
}

/// As [`monthly`], a point a day.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/net-worth-daily-evolution partial
pub async fn daily(
    Authenticated(user): Authenticated<User>,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (from, to) = range.validated()?;

    Ok(Json(net_worth::evolution(&user, from, to, true, true).await?))
}
