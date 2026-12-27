//! One account's balance over a range, for its chart.

use laravel::prelude::*;
use serde_json::Value;

use super::validated_period;
use crate::http::handlers::api_v1::input::ApiInput;
use crate::models::{Account, User};
use crate::services::balance_evolution;
use crate::services::period::Period;

/// The balance at the end of each month of the range, then, for a loan or a property, the next
/// twelve months projected from the owner's today.
// @parity route:GET /api/dashboard/account/{account}/balance-evolution
pub async fn monthly(
    Authenticated(user): Authenticated<User>,
    account: Account,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let period = authorized_period(&user, &account, &request)?;

    Ok(Json(balance_evolution::monthly(&user, account, period).await?))
}

/// The balance at the end of every day of the range.
// @parity route:GET /api/dashboard/account/{account}/daily-balance-evolution
pub async fn daily(
    Authenticated(user): Authenticated<User>,
    account: Account,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let period = authorized_period(&user, &account, &request)?;

    Ok(Json(balance_evolution::daily(&user, account, period).await?))
}

/// Another user's account is refused before its range is validated.
fn authorized_period(user: &User, account: &Account, request: &Request) -> laravel::Result<Period> {
    if account.user_id != user.id {
        return Err(laravel::abort(403));
    }

    validated_period(&ApiInput::query(request), |_| {})
}
