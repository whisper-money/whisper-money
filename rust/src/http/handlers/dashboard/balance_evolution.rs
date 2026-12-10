//! One account's balance over a range, for its chart.

use laravel::prelude::*;
use laravel::time::civil::Date;
use serde_json::Value;

use super::Range;
use crate::models::{Account, User};
use crate::services::balance_evolution;

/// The balance at the end of each month of the range, then, for a loan or a property, the next
/// twelve months projected from the owner's today.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/account/{account}/balance-evolution partial
pub async fn monthly(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (start, end) = authorized_range(&user, &account, &range)?;

    Ok(Json(balance_evolution::monthly(&user, account, start, end).await?))
}

/// The balance at the end of every day of the range.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/account/{account}/daily-balance-evolution partial
pub async fn daily(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (start, end) = authorized_range(&user, &account, &range)?;

    Ok(Json(balance_evolution::daily(&user, account, start, end).await?))
}

/// Another user's account is refused before its range is validated.
fn authorized_range(user: &User, account: &Account, range: &Range) -> laravel::Result<(Date, Date)> {
    if account.user_id != user.id {
        return Err(laravel::abort(403));
    }

    range.validated()
}
