//! `App\Services\MonthlySummary`: the frozen report of a closed month.
//!
//! Ported: `SummaryBuilder`, `CardPicker`, `ReportPresenter`, `AchievementsSection`, `EmailPresenter`
//! ([`email`]), the card presenter and renderer ([`card`], with `Summaries::prepareCards` and
//! `primaryCardUrl`), `Summaries` ([`summaries`]), `Readiness` ([`readiness`]) and
//! `AnalysisWriter::eligible`. The rest of `AnalysisWriter` is AI work (D5).

pub mod achievements;
pub mod builder;
pub mod card;
pub mod card_picker;
pub mod email;
pub mod readiness;
pub mod report;
pub mod summaries;

pub use readiness::{has_data_for, has_history_before};

use serde_json::{Value, json};

use crate::http::middleware::current_language;
use crate::models::{AiConsent, MonthlySummary, User};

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

/// A payload value as PHP's `(string)` cast writes it.
#[must_use]
pub fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null | Value::Bool(false) => String::new(),
        Value::Bool(true) => "1".to_owned(),
        Value::Number(number) if number.is_f64() => {
            crate::support::money::php_float_string(number.as_f64().unwrap_or_default())
        }
        other => other.to_string(),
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

/// Whether the reader gets the Pro sections of the report, the analysis among them: the plan that
/// carries AI suggestions, and a consent to them (`AnalysisWriter::eligible`).
///
/// # Errors
///
/// Fails when the subscription or the consents can't be read.
pub async fn analysis_eligible(user: &User) -> laravel::Result<bool> {
    if !user.has_pro_plan().await? {
        return Ok(false);
    }

    user.ai_consents()
        .filter(AiConsent::active(AiConsent::SCOPE_FINANCE, AiConsent::DEFAULT_VERSION))
        .exists()
        .await
}

/// The dashboard notice: the newest summary sent, unless it was put away, with its headline
/// (`DashboardController::latestSummary`). An older month never takes its place: "your February
/// summary" in April reads as a bug.
///
/// # Errors
///
/// Fails when the summaries can't be read.
pub async fn dashboard_notice(user: &User) -> laravel::Result<Value> {
    let summary = MonthlySummary::sent_to(user).first().await?;
    let Some(summary) = summary.filter(|summary| summary.dismissed_at.is_none()) else {
        return Ok(Value::Null);
    };
    let language = current_language();
    let money_locale = user.formatting_locale();
    let report = report::Report::new(&summary, &language, &money_locale);

    Ok(json!({
        "id": summary.id,
        "monthLabel": report.month_in_sentence(),
        "headline": report.headline(),
    }))
}
