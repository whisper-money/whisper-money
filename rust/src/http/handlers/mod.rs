pub mod account_balances;
pub mod accounts;
pub mod auth;
pub mod pages;
pub mod settings;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;

use crate::http::middleware::current_language;
use crate::locale::Translations;

/// `__($key)` in the request's language.
pub fn translate(key: &str) -> String {
    Translations::of(&current_language()).get(key)
}
