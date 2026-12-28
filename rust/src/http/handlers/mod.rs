pub mod account_balances;
pub mod accounts;
pub mod achievements;
pub mod admin;
pub mod ai;
pub mod api_v1;
pub mod auth;
pub mod budgets;
pub mod cashflow;
pub mod category_monthly_breakdown;
pub mod converted_amounts;
pub mod dashboard;
pub mod documentation;
pub mod email_unsubscribe;
pub mod exchange_rate;
pub mod forecast;
pub mod full_imports;
pub mod import_configs;
pub mod import_data;
pub mod integration_requests;
pub mod marketing;
pub mod mcp;
pub mod monthly_summaries;
pub mod newsletter_opens;
pub mod notifications;
pub mod oauth;
pub mod onboarding;
pub mod open_banking;
pub mod pages;
pub mod planning;
pub mod saved_filters;
pub mod savings_goals;
pub mod ses_feedback;
pub mod settings;
pub mod sitemap;
pub mod stripe_payment;
pub mod stripe_webhook;
pub mod subscribe;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;
pub mod transaction_sync;
pub mod transactions;
pub mod trial_banner_dismissal;
pub mod uncategorized_prompt;
pub mod widgets;

/// A response the browser keeps no copy of (`Cache-Control: no-store, private`).
pub fn private(response: laravel::http::Response) -> laravel::http::Response {
    response.with_header("Cache-Control", "no-store, private")
}

/// A list as JSON sends it, or as a form's `field[0]=…` fields read back: an object keyed by
/// position.
pub(crate) fn list_items(list: &serde_json::Value) -> Vec<&serde_json::Value> {
    match list {
        serde_json::Value::Array(items) => items.iter().collect(),
        serde_json::Value::Object(entries) => entries.values().collect(),
        _ => Vec::new(),
    }
}

/// Whether an input value is empty: `null`, `false`, `0`, `""`, `"0"` and an empty list or object
/// are.
pub(crate) fn is_empty_value(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => true,
        serde_json::Value::Bool(flag) => !flag,
        serde_json::Value::Number(number) => number.as_f64() == Some(0.0),
        serde_json::Value::String(text) => text.is_empty() || text == "0",
        serde_json::Value::Array(items) => items.is_empty(),
        serde_json::Value::Object(fields) => fields.is_empty(),
    }
}

/// Whether an input value is a yes: `true`, `1`, or the text `1`, `true`, `on` or `yes`.
pub(crate) fn boolean_input(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Bool(flag) => *flag,
        serde_json::Value::Number(number) => number.as_i64() == Some(1),
        serde_json::Value::String(text) => matches!(text.to_ascii_lowercase().trim(), "1" | "true" | "on" | "yes"),
        _ => false,
    }
}

pub use crate::locale::translate;

/// The `required` error on each of `fields`, for a check a controller runs after validation.
#[must_use]
pub fn required_errors(fields: &[&str]) -> laravel::validation::InvalidInput {
    let mut errors = laravel::validation::InvalidInput::new();
    for field in fields {
        errors.add(*field, translate("This field is required."));
    }
    errors
}

/// A path segment as one of an enum's values, or a 404.
pub(crate) fn enum_segment<T: serde::de::DeserializeOwned>(value: &str) -> laravel::Result<T> {
    serde_json::from_value(serde_json::Value::from(value)).map_err(|_| laravel::abort(404))
}
