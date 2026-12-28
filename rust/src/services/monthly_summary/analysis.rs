//! `App\Services\MonthlySummary\AnalysisWriter` and its `MonthlySummaryAgent`: the "why this
//! happened" paragraphs that open a reader's monthly summary, written once by the model and stored
//! on the summary.
//!
//! The model gets the frozen figures with every amount and percentage already written the way the
//! reader sees them, and never a transaction, a merchant or a description: the email promises so.

use laravel::model::update;
use laravel::time::ToSpan;
use serde_json::{Map, Value};

use crate::config::ai_monthly_summary::AiMonthlySummary;
use crate::models::{MonthlySummary, User};
use crate::services::ai::client::{self, Prompt};
use crate::services::monthly_summary::{analysis_eligible, as_float, as_int, as_text};
use crate::support::{dates, figures, json_encoding, strings};

/// `MonthlySummaryAgent::instructions()`, with `{language}` and `{month}` to fill in.
const INSTRUCTIONS: &str = include_str!("../ai/prompts/monthly_summary.txt");

/// Every money figure in the payload, by path.
const MONEY_PATHS: [&str; 28] = [
    "net_worth.current",
    "net_worth.previous",
    "net_worth.diff",
    "net_worth.history.*.value",
    "cashflow.income",
    "cashflow.expense",
    "cashflow.net",
    "cashflow.previous.income",
    "cashflow.previous.expense",
    "cashflow.previous.net",
    "categories.total",
    "categories.top.*.amount",
    "categories.top.*.previous_amount",
    "biggest_drop.amount",
    "biggest_drop.previous_amount",
    "invested.contributed",
    "invested.value",
    "invested.gain",
    "budgets.overspent.*.over_by",
    "goal.saved",
    "goal.target",
    "goal.monthly_pace",
    "monthly_goals.saved",
    "monthly_goals.target",
    "monthly_goals.goals.*.saved",
    "monthly_goals.goals.*.target",
    "monthly_goals.goals.*.difference",
    "todos.uncategorised.amount",
];

/// Every percentage in the payload, by path.
const PERCENT_PATHS: [&str; 11] = [
    "net_worth.diff_percent",
    "net_worth.year_percent",
    "cashflow.savings_rate",
    "cashflow.previous.savings_rate",
    "cashflow.expense_change_percent",
    "savings_rate_history.*.rate",
    "categories.top_share",
    "categories.top.*.share",
    "categories.top.*.change_percent",
    "biggest_drop.change_percent",
    "goal.percent",
];

/// Whether the analysis is switched on at all (`enabled()`).
///
/// # Errors
///
/// Fails when a PHP test's override doesn't deserialize.
pub async fn enabled() -> laravel::Result<bool> {
    AiMonthlySummary::enabled().await
}

/// `write()`: the analysis onto the summary, unless it already has one, the analysis is switched
/// off, or the reader isn't entitled to it. The text, or `None` when there is none.
///
/// # Errors
///
/// The last [`AiError`](client::AiError) when every attempt found the model unreachable, as PHP hands back its
/// `ConnectionException` or `FailoverableException`; or a failure to read the reader or store the
/// text.
pub async fn write(summary: &mut MonthlySummary, user: &User) -> laravel::Result<Option<String>> {
    if summary.ai_analysis.is_some() {
        return Ok(summary.ai_analysis.clone());
    }
    if !enabled().await? || !analysis_eligible(user).await? {
        return Ok(None);
    }
    let Some(analysis) = draft(summary, user).await? else {
        return Ok(None);
    };

    let generated_at = laravel::now().timestamp();
    update!(MonthlySummary::query().filter(MonthlySummary::id.eq(summary.id)) {
        ai_analysis: Some(analysis.clone()),
        ai_generated_at: Some(generated_at),
    })
    .await?;
    summary.ai_analysis = Some(analysis.clone());
    summary.ai_generated_at = Some(generated_at);

    Ok(Some(analysis))
}

/// `draft()`: the analysis, stored nowhere. A model that can't be reached is tried
/// `ai_monthly_summary.attempts` times with a growing pause; once they are spent the last failure
/// is handed back, since only the caller knows whether another pass is coming. Any other failure
/// is a bug: reported, and no analysis.
///
/// # Errors
///
/// The last transient [`AiError`](client::AiError) once the attempts are spent.
pub async fn draft(summary: &MonthlySummary, user: &User) -> laravel::Result<Option<String>> {
    let config = AiMonthlySummary::current().await?;
    let attempts = config.attempts.max(1);
    let mut last_transient = None;

    for attempt in 1..=attempts {
        match prompt_once(summary, user, &config).await {
            Ok(text) => return Ok(text),
            Err(error) if client::is_transient(&error) => {
                tracing::warn!(
                    summary_id = %summary.id,
                    attempt,
                    exception = error.to_string(),
                    "Monthly summary analysis attempt failed."
                );
                last_transient = Some(error);
                // After the last attempt too, as PHP's `Sleep::for()` does.
                laravel::task::sleep((attempt * 500).milliseconds()).await;
            }
            Err(error) => {
                laravel::report(error);
                return Ok(None);
            }
        }
    }

    Err(last_transient.expect("at least one attempt"))
}

async fn prompt_once(
    summary: &MonthlySummary,
    user: &User,
    config: &AiMonthlySummary,
) -> laravel::Result<Option<String>> {
    let locale = user.preferred_locale();
    let instructions = INSTRUCTIONS
        .replace("{language}", language_of(locale))
        .replace("{month}", &dates::month_and_year(summary.period_start(), locale));
    let text = payload_for(&summary.payload, &user.formatting_locale());
    let answer = client::send(&Prompt {
        instructions: &instructions,
        schema: None,
        text: &text,
        provider: &config.provider,
        model: &config.model,
        timeout_seconds: config.timeout,
    })
    .await?;

    // The email renders paragraphs of plain text: markdown fences would show verbatim.
    let analysis = strings::trim(&answer.text.replace('`', "")).to_owned();
    if analysis.is_empty() {
        return Ok(None);
    }
    let limit = usize::try_from(config.max_length - 1).unwrap_or(0);

    Ok(Some(strings::limit(&analysis, limit, "…")))
}

/// The language the model is asked to write in, by app locale (`LANGUAGES`).
fn language_of(locale: &str) -> &'static str {
    match locale {
        "es" => "Spanish (Spain)",
        "fr" => "French",
        _ => "English",
    }
}

/// `payloadFor()`: the frozen figures with every amount and percentage written the way the reader
/// sees them elsewhere, in their region's format rather than their language's.
#[must_use]
pub fn payload_for(payload: &Value, format_locale: &str) -> String {
    let mut payload = as_decoded_array(payload.clone());
    let currency = match payload.get("currency") {
        None | Some(Value::Null) => "EUR".to_owned(),
        Some(currency) => as_text(currency),
    };

    for path in MONEY_PATHS {
        rewrite(&mut payload, path, &|value| {
            figures::money_in(as_int(value), &currency, format_locale, None)
        });
    }
    for path in PERCENT_PATHS {
        rewrite(&mut payload, path, &|value| {
            figures::percent(as_float(value), format_locale, false, 1)
        });
    }

    json_encoding::encode_unescaped(&payload)
}

/// `rewrite()`: one dotted path, a `*` standing for every item of a list, formatted where it holds
/// a number and left alone where it is absent.
fn rewrite(payload: &mut Value, path: &str, format: &dyn Fn(&Value) -> String) {
    let segments: Vec<&str> = path.split('.').collect();
    rewrite_at(payload, &segments, format);
}

fn rewrite_at(target: &mut Value, segments: &[&str], format: &dyn Fn(&Value) -> String) {
    let Some((segment, rest)) = segments.split_first() else {
        if target.is_number() {
            *target = Value::String(format(target));
        }
        return;
    };

    match (target, *segment) {
        (Value::Array(items), "*") => {
            for item in items {
                rewrite_at(item, rest, format);
            }
        }
        (Value::Array(items), index) => {
            if let Some(item) = index.parse::<usize>().ok().and_then(|index| items.get_mut(index)) {
                rewrite_at(item, rest, format);
            }
        }
        (Value::Object(map), key) if key != "*" => {
            if let Some(item) = map.get_mut(key) {
                rewrite_at(item, rest, format);
            }
        }
        _ => {}
    }
}

/// The payload as PHP holds it after `json_decode($json, true)`: an object with no keys, or with
/// the keys `0` to `n - 1` in order, is a list, and `json_encode` writes it as one.
fn as_decoded_array(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let is_list = map.keys().enumerate().all(|(index, key)| *key == index.to_string());
            let items = map.into_iter().map(|(key, item)| (key, as_decoded_array(item)));
            if is_list {
                Value::Array(items.map(|(_, item)| item).collect())
            } else {
                Value::Object(items.collect::<Map<String, Value>>())
            }
        }
        Value::Array(items) => Value::Array(items.into_iter().map(as_decoded_array).collect()),
        other => other,
    }
}
