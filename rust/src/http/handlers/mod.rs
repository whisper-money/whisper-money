pub mod account_balances;
pub mod accounts;
pub mod auth;
pub mod cashflow;
pub mod category_monthly_breakdown;
pub mod converted_amounts;
pub mod dashboard;
pub mod email_unsubscribe;
pub mod exchange_rate;
pub mod full_imports;
pub mod import_configs;
pub mod import_data;
pub mod onboarding;
pub mod pages;
pub mod saved_filters;
pub mod savings_goals;
pub mod ses_feedback;
pub mod settings;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;
pub mod transaction_sync;
pub mod transactions;
pub mod uncategorized_prompt;

use crate::http::middleware::current_language;
use crate::locale::Translations;

/// A response the browser keeps no copy of (`Cache-Control: no-store, private`).
pub fn private(response: laravel::http::Response) -> laravel::http::Response {
    response.with_header("Cache-Control", "no-store, private")
}

/// `__($key)` in the request's language.
pub fn translate(key: &str) -> String {
    Translations::of(&current_language()).get(key)
}

/// Laravel's `required` error on each of `fields`, for a check a controller runs after validation.
#[must_use]
pub fn required_errors(fields: &[&str]) -> laravel::validation::InvalidInput {
    let mut errors = laravel::validation::InvalidInput::new();
    for field in fields {
        errors.add(*field, translate("This field is required."));
    }
    errors
}
