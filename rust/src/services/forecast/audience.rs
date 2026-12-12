//! Who the forecast's background work is for (`ForecastAudience`): users with the `Forecast` flag
//! on. Everyone else is left alone, so the listeners, jobs and the refresh do nothing for them and
//! store nothing.

use laravel::feature::HasFeatures;
use laravel::str::Uuid;

use crate::features;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{ForecastItem, Transaction, User};

/// `isActive()`.
///
/// # Errors
///
/// Fails when the flag can't be read or stored.
pub async fn is_active(user: &User) -> laravel::Result<bool> {
    user.features().active(features::forecast).await
}

/// Whether a user's transactions are worth matching: they have a line to match against and the
/// flag on. The lines are checked first: it is the cheaper question, and checking the flag first
/// would store a resolved value for every user whose transactions move.
///
/// # Errors
///
/// Fails when the lines or the flag can't be read.
pub async fn matches_transactions_of(user: &User) -> laravel::Result<bool> {
    Ok(has_lines(user.id).await? && is_active(user).await?)
}

/// [`matches_transactions_of`] from a transaction.
///
/// # Errors
///
/// Fails when the lines, the owner or the flag can't be read.
pub async fn matches_transaction(transaction: &Transaction) -> laravel::Result<bool> {
    matches_transactions_of_owner(transaction.user_id).await
}

/// [`matches_transactions_of`] by the owner's id, loading the owner only when they have a line: it
/// runs on every transaction write. A deleted owner has no forecast.
///
/// # Errors
///
/// Fails when the lines, the owner or the flag can't be read.
pub async fn matches_transactions_of_owner(user_id: Uuid) -> laravel::Result<bool> {
    if !has_lines(user_id).await? {
        return Ok(false);
    }
    let owner = User::query()
        .filter(User::id.eq(user_id) & User::not_deleted())
        .first()
        .await?;
    match owner {
        Some(user) => is_active(&user).await,
        None => Ok(false),
    }
}

async fn has_lines(user_id: Uuid) -> laravel::Result<bool> {
    ForecastItem::query()
        .filter(ForecastItem::user_id.eq(user_id) & ForecastItem::not_deleted() & ForecastItem::not_archived())
        .exists()
        .await
}
