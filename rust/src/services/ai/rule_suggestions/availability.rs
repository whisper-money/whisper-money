//! `App\Services\Ai\RuleSuggestionAvailability`: who may ask for rule suggestions, and when the
//! last run that produced some holds off the next.

use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};

use crate::config::ai::AiSuggestions;
use crate::enums::SuggestionRunStatus;
use crate::models::concerns::SoftDeletes;
use crate::models::{SuggestionRun, Transaction};

/// `RuleSuggestionAvailability::transactionCount()`: the user's transactions, estimates left out.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn transaction_count(user_id: Uuid) -> laravel::Result<u64> {
    Transaction::query()
        .filter(Transaction::user_id.eq(user_id) & Transaction::not_deleted() & Transaction::without_estimates())
        .count()
        .await
}

/// `estimateCount()`: the estimates [`transaction_count`] leaves out, so a user who just typed
/// some in is told why they don't count.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn estimate_count(user_id: Uuid) -> laravel::Result<u64> {
    Transaction::query()
        .filter(Transaction::user_id.eq(user_id) & Transaction::not_deleted() & Transaction::estimates())
        .count()
        .await
}

/// `isEligible()`: whether the user has enough transactions for suggestions to be worth it.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn is_eligible(user_id: Uuid) -> laravel::Result<bool> {
    let minimum = AiSuggestions::eligibility_min_transactions().await?;

    Ok(i64::try_from(transaction_count(user_id).await?)? >= minimum)
}

/// `latestRun()`: the user's latest run, whatever came of it.
///
/// # Errors
///
/// Fails when the runs can't be read.
pub async fn latest_run(user_id: Uuid) -> laravel::Result<Option<SuggestionRun>> {
    SuggestionRun::query()
        .filter(SuggestionRun::user_id.eq(user_id))
        .order_by(SuggestionRun::created_at.desc())
        .first()
        .await
}

/// `latestSuccessfulRun()`: the user's latest completed run.
///
/// # Errors
///
/// Fails when the runs can't be read.
pub async fn latest_successful_run(user_id: Uuid) -> laravel::Result<Option<SuggestionRun>> {
    SuggestionRun::query()
        .filter(SuggestionRun::user_id.eq(user_id) & SuggestionRun::status.eq(SuggestionRunStatus::Completed))
        .order_by(SuggestionRun::created_at.desc())
        .first()
        .await
}

/// `throttledUntil()`: when the latest completed run stops holding off the next one, if it still
/// does.
///
/// # Errors
///
/// Fails when the runs can't be read.
pub async fn throttled_until(user_id: Uuid) -> laravel::Result<Option<Timestamp>> {
    let Some(created_at) = latest_successful_run(user_id).await?.and_then(|run| run.created_at) else {
        return Ok(None);
    };
    let days = laravel::config().section::<AiSuggestions>().throttle_days;
    let until = created_at.saturating_add((days * 24).hours())?;

    Ok((until > laravel::now().timestamp()).then_some(until))
}

/// `isThrottled()`.
///
/// # Errors
///
/// Fails when the runs can't be read.
pub async fn is_throttled(user_id: Uuid) -> laravel::Result<bool> {
    Ok(throttled_until(user_id).await?.is_some())
}
