//! `App\Services\Ai\ReportSummarizer` and its `ReportSummaryAgent`: the best-effort summary that
//! opens a scheduled stats report on Discord, comparing the report's figures with the previous
//! run's. A missing key, an outage or a slow answer never keeps the report from being posted: every
//! failure gives no summary.

use laravel::cache;
use laravel::time::ToSpan;
use serde_json::{Value, json};

use crate::config::ai::AiReports;
use crate::services::ai::client::{self, Prompt};
use crate::support::{json_encoding, strings};

/// `ReportSummaryAgent::instructions()`, with `{context}` to fill in.
const INSTRUCTIONS: &str = include_str!("prompts/report_summary.txt");

/// How long a run's figures are kept for the next run to compare against: comfortably longer than
/// the monthly report's cadence.
const BASELINE_DAYS: i64 = 70;

/// The longest summary, ellipsis included: the report's table takes most of a Discord embed.
const MAX_SUMMARY_LENGTH: usize = 900;

/// `summarize()`: the summary of `payload`, the figures of the report `report_key` describes with
/// `context`, or `None`. Unless `remember` is off (a dry run), the figures become the next run's
/// baseline.
pub async fn summarize(report_key: &str, context: &str, payload: &Value, remember: bool) -> Option<String> {
    let answer = match prompt(report_key, context, payload, remember).await {
        Ok(answer) => answer,
        // Overloaded, rate-limited or unreachable is expected, not a bug.
        Err(error) if client::is_transient(&error) => {
            tracing::warn!(
                report = report_key,
                exception = error.to_string(),
                "Report AI summary skipped: provider transient failure."
            );
            return None;
        }
        Err(error) => {
            laravel::report(error);
            return None;
        }
    };

    // The summary is prepended to a fenced table: a stray backtick would swallow the table.
    let summary = strings::trim(&answer.replace('`', "")).to_owned();

    (!summary.is_empty()).then(|| strings::limit(&summary, MAX_SUMMARY_LENGTH - 1, "…"))
}

async fn prompt(report_key: &str, context: &str, payload: &Value, remember: bool) -> laravel::Result<String> {
    let previous = baseline(report_key, payload, remember).await?;
    let text = json_encoding::encode_unescaped(&json!({
        "current": payload,
        "previous": previous.as_ref().and_then(|previous| previous.get("payload")).unwrap_or(&Value::Null),
        "previous_captured_at": previous
            .as_ref()
            .and_then(|previous| previous.get("captured_at"))
            .unwrap_or(&Value::Null),
    }));
    let config = laravel::config().section::<AiReports>().clone();
    let instructions = INSTRUCTIONS.replace("{context}", context);
    let answer = client::send(&Prompt {
        instructions: &instructions,
        schema: None,
        text: &text,
        provider: &config.provider,
        model: &config.model,
        timeout_seconds: config.timeout,
    })
    .await?;

    Ok(answer.text)
}

/// `baseline()`: the previous run's figures and when they were captured; unless this is a dry run,
/// the current ones are left as the next run's. A same-day re-run keeps the stored baseline, so a
/// report re-run by hand can't overwrite the period the next scheduled run compares against.
///
/// A value PHP's cache wrote (`serialize()`d) doesn't decode here and reads as no baseline.
async fn baseline(report_key: &str, payload: &Value, remember: bool) -> laravel::Result<Option<Value>> {
    let key = format!("report_summary_baseline:{report_key}");
    let previous = cache::get::<Value>(&key).await.ok().flatten().filter(Value::is_object);
    let now = laravel::now();
    let today = now.strftime("%Y-%m-%d").to_string();
    let captured_today = previous
        .as_ref()
        .and_then(|previous| previous.get("captured_at"))
        .and_then(Value::as_str)
        .is_some_and(|captured_at| captured_at.starts_with(&today));

    if remember && !captured_today {
        let current = json!({
            "captured_at": now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            "payload": payload,
        });
        cache::put(&key, current, (BASELINE_DAYS * 24).hours()).await?;
    }

    Ok(previous)
}
