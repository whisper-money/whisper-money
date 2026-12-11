//! `App\Services\MonthlySummary`: the frozen report of a closed month.
//!
//! Ported: `SummaryBuilder`, `CardPicker` and the part of `Readiness` the builder reads.
//! Left for the next parts of C5: `ReportPresenter`, `EmailPresenter`, the card presenter and
//! renderer, `Summaries` (freezing and the cards it warms), the rest of `Readiness` (the send
//! command's checks), `AchievementsSection` (C6) and `AnalysisWriter` (AI, D5).

pub mod builder;
pub mod card_picker;

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::Value;

use crate::models::Transaction;
use crate::models::concerns::SoftDeletes;

/// Whether the user has a transaction dated inside the month (`Readiness::hasDataFor`).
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

/// Whether the user has a month before this one to compare it with (`Readiness::hasHistoryBefore`).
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

/// A payload figure as PHP's `(int)` reads it: `0` for `null` and anything without a number.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "PHP's (int) cast truncates")]
pub fn as_int(value: &Value) -> i64 {
    match value {
        Value::Number(number) => number.as_i64().unwrap_or_else(|| number.as_f64().unwrap_or(0.0) as i64),
        Value::Bool(flag) => i64::from(*flag),
        Value::String(text) => text.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// A payload figure as PHP's `(float)` reads it.
#[must_use]
pub fn as_float(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        Value::String(text) => text.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// A payload figure as PHP's `(bool)` reads it.
#[must_use]
pub fn as_bool(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}
