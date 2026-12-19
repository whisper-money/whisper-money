//! What happened in a reader's data while they weren't looking (`App\Services\Notifications\WhileAwayRecap`):
//! the bank rows that synced in since their last visit, how many of those still need a category,
//! and how this month's spending compares to the same stretch of the last one.
//!
//! Counts and a percentage only, never an amount: like the monthly summary email, whatever this
//! feeds sits in an inbox for years.

use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;

use crate::enums::TransactionSource;
use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};
use crate::services::cashflow_aggregate;
use crate::services::period::Period;
use crate::support::dates::end_of_day;

/// Too few days into the month and the comparison is one or two bills against one or two bills,
/// which says nothing worth an email.
const MIN_DAYS_INTO_MONTH: i8 = 7;

/// Rows a bank or provider sync writes: manual and imported ones are the reader's own doing, so
/// they can't have arrived while they were away.
const SYNCED_SOURCES: [TransactionSource; 2] = [TransactionSource::EnableBanking, TransactionSource::Wise];

/// The recap the inactive-banked email is written from, with PHP's array keys.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recap {
    pub new_transactions: i64,
    pub uncategorized: i64,
    /// Month-to-date spending against the same days of last month, a signed percentage rounded to
    /// one decimal (positive is more), or nothing when there is nothing fair to compare against.
    pub spending_change: Option<f64>,
}

/// `WhileAwayRecap::for()`: rows count by when they were stored, not by their date, since the
/// point is what arrived while the reader was away.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn recap(user: &User, synced_since: Timestamp) -> laravel::Result<Recap> {
    let synced = Transaction::user_id.eq(user.id)
        & Transaction::not_deleted()
        & Transaction::source.is_in(SYNCED_SOURCES)
        & Transaction::split_parent_id.is_null()
        & Transaction::created_at.ge(synced_since);

    let new_transactions = Transaction::query().filter(synced.clone()).count().await?;
    let uncategorized = Transaction::query()
        .filter(synced & Transaction::category_id.is_null())
        .count()
        .await?;

    Ok(Recap {
        new_transactions: i64::try_from(new_transactions).unwrap_or(i64::MAX),
        uncategorized: i64::try_from(uncategorized).unwrap_or(i64::MAX),
        spending_change: spending_change(user).await?,
    })
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64's mantissa")]
async fn spending_change(user: &User) -> laravel::Result<Option<f64>> {
    let today = user.local_now().date();
    if today.day() < MIN_DAYS_INTO_MONTH {
        return Ok(None);
    }

    // `subMonthNoOverflow()`: the 31st of March is the 28th (or 29th) of February.
    let last_month = today.saturating_sub(1.month());
    let current = Period {
        from: today.first_of_month().into(),
        to: end_of_day(today),
    };
    let previous = Period {
        from: last_month.first_of_month().into(),
        to: end_of_day(last_month),
    };
    let summary = cashflow_aggregate::summary(user.id, &user.currency_code, current, previous).await?;

    let expense = |which: &str| summary[which]["expense"].as_f64().unwrap_or_default();
    let (spent, spent_before) = (expense("current"), expense("previous"));
    if spent_before <= 0.0 || spent <= 0.0 {
        return Ok(None);
    }

    Ok(Some(round_to_tenth((spent - spent_before) / spent_before * 100.0)))
}

/// PHP's `round($value, 1)`: half away from zero, on the decimal the value prints as, so a 12.25
/// stored as 12.2499… still rounds up.
fn round_to_tenth(value: f64) -> f64 {
    let printed: f64 = format!("{value:.15}").parse().unwrap_or(value);

    (printed * 10.0).round() / 10.0
}
