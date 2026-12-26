//! `App\Services\MonthlySummary\Readiness`: whether a user's closed month can be reported yet.
//!
//! There is no "I have finished importing" signal in the product, and most onboarded users have no
//! bank connected, so the proxy is one condition rather than one per account type: has anything
//! happened in the new month? A successful sync counts, and so does a transaction created by hand
//! or by import. Requiring both would deadlock the mixed user, whose abandoned manual account would
//! block their bank-fed report forever.

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::enums::BankingConnectionStatus;
use crate::models::concerns::SoftDeletes;
use crate::models::{BankingConnection, Transaction, User};
use crate::support::dates::utc;

/// The month is worth reporting and every source has reported in (`isReady`).
///
/// # Errors
///
/// Fails when the transactions or the connections can't be read.
pub async fn is_ready(user: &User, month: Date) -> laravel::Result<bool> {
    Ok(has_data_for(user.id, month).await? && has_activity_after(user, month).await?)
}

/// Whether the user has a transaction dated inside the month (`hasDataFor`): without one there is
/// no report to write.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn has_data_for(user_id: Uuid, month: Date) -> laravel::Result<bool> {
    Transaction::query()
        .filter(
            Transaction::user_id.eq(user_id)
                & Transaction::not_deleted()
                & Transaction::transaction_date.between(month.first_of_month(), month.last_of_month()),
        )
        .exists()
        .await
}

/// Whether the user has a month before this one to compare it with (`hasHistoryBefore`).
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn has_history_before(user_id: Uuid, month: Date) -> laravel::Result<bool> {
    match month.first_of_month().yesterday() {
        Ok(previous) => has_data_for(user_id, previous).await,
        Err(_) => Ok(false),
    }
}

/// Signs of life in the month after the closed one: a bank that synced, or a transaction the user
/// created (`hasActivityAfter`). `last_synced_at` is only written when a sync succeeds, so its
/// presence already means a satisfactory one.
///
/// # Errors
///
/// Fails when the connections or the transactions can't be read.
pub async fn has_activity_after(user: &User, month: Date) -> laravel::Result<bool> {
    let Ok(next) = month.first_of_month().checked_add(1.month()) else {
        return Ok(false);
    };
    let from = utc(next.at(0, 0, 0, 0));

    let synced = BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(user.id)
                & BankingConnection::not_deleted()
                & BankingConnection::status.eq(BankingConnectionStatus::Active)
                & BankingConnection::last_synced_at.ge(from),
        )
        .exists()
        .await?;
    if synced {
        return Ok(true);
    }

    Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::created_at.ge(from))
        .exists()
        .await
}

/// Who is worth nudging: someone already using the app and caught mid-month, not a dormant account
/// (`deservesReminder`). "Update your data" to every onboarded user without a closed month would be
/// a reactivation blast dressed up as an operational notice.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn deserves_reminder(user: &User, month: Date) -> laravel::Result<bool> {
    let month_ago = laravel::now().timestamp() - (30 * 24).hours();
    if user.last_active_at.is_none_or(|active| active < month_ago) {
        return Ok(false);
    }

    Ok(has_data_for(user.id, month).await? || has_history_before(user.id, month).await?)
}
