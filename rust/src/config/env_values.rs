//! The environment as the PHP app's `env()` reads it, for the config sections that mirror
//! `config/*.php`: production runs Rust with PHP's environment file, so every setting must come
//! out as PHP makes it. [`apply`] lists the sections read this way; the mail transport reads it in
//! its own section (`config::mail`).
//!
//! The framework's `Env` reads a blank variable, `null` and `empty` as unset, so the default
//! applies, and parses `on`/`off`/`yes`/`no` as booleans. PHP's `env()` returns `''` for a blank
//! variable, maps only `true`, `false`, `empty` and `null` (with or without parentheses, in any
//! case), and leaves everything else a string, which each config file then casts its own way.
//! [`EnvValues`] returns PHP's value, and [`Value`] has PHP's casts.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use laravel::config::{Config, Env};
use laravel::cookie::SameSite;

use crate::locale::DEFAULT_LANGUAGE;
use crate::rules::{cast_to_float, cast_to_int};

/// What `env()` returns for a variable that is set.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Text(String),
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl Value {
    /// A raw variable as `Env::get()` maps it: the words first, then a matching pair of quotes
    /// stripped (`\A(['"])(.*)\1\z`, so not across a line break).
    #[must_use]
    pub fn read(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "true" | "(true)" => return Self::Bool(true),
            "false" | "(false)" => return Self::Bool(false),
            "empty" | "(empty)" => return Self::Text(String::new()),
            "null" | "(null)" => return Self::Null,
            _ => {}
        }

        Self::Text(unquote(raw).to_owned())
    }

    /// `(bool)`: null, `''` and `'0'` are false.
    #[must_use]
    pub fn to_bool(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(value) => *value,
            Self::Text(text) => !is_falsy(text),
        }
    }

    /// The value's `(string)` when it is truthy, for a consumer that tests it so (`?:`, `if ($x)`,
    /// `empty()`): null, false, `''` and `'0'` give none.
    #[must_use]
    pub fn to_truthy_text(&self) -> Option<String> {
        self.to_bool().then(|| self.to_text())
    }

    /// `filter_var($value, FILTER_VALIDATE_BOOLEAN)`: true only for `'1'`, `'true'`, `'on'` and
    /// `'yes'` (trimmed, in any case), and for `true`.
    #[must_use]
    pub fn to_filter_bool(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(value) => *value,
            Self::Text(text) => matches!(
                crate::support::strings::trim(text).to_ascii_lowercase().as_str(),
                "1" | "true" | "on" | "yes"
            ),
        }
    }

    /// The value as `json_encode()` writes it, for a setting PHP hands the frontend as it is.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(value) => serde_json::Value::Bool(*value),
            Self::Text(text) => serde_json::Value::String(text.clone()),
        }
    }

    /// `(int)`: a string's leading number, truncated; 0 without one.
    #[must_use]
    pub fn to_int(&self) -> i64 {
        match self {
            Self::Null => 0,
            Self::Bool(value) => i64::from(*value),
            Self::Text(text) => cast_to_int(text),
        }
    }

    /// `(int)` into a narrower type, clamped to its bounds where PHP's 64 bits would hold more.
    #[must_use]
    pub fn to_int_as<T: TryFrom<i64>>(&self, min: T, max: T) -> T {
        let value = self.to_int();

        T::try_from(value).unwrap_or(if value < 0 { min } else { max })
    }

    /// `(float)`: a string's leading number; 0 without one.
    #[must_use]
    pub fn to_float(&self) -> f64 {
        match self {
            Self::Null => 0.0,
            Self::Bool(value) => f64::from(u8::from(*value)),
            Self::Text(text) => cast_to_float(text),
        }
    }

    /// `(string)`: null and false are `''`, true is `'1'`. A setting PHP leaves uncast reads
    /// this too where Rust holds it as a string.
    #[must_use]
    pub fn to_text(&self) -> String {
        match self {
            Self::Null | Self::Bool(false) => String::new(),
            Self::Bool(true) => "1".to_owned(),
            Self::Text(text) => text.clone(),
        }
    }

    /// A nullable string: null stays none, anything else its `(string)`.
    #[must_use]
    pub fn to_optional_text(&self) -> Option<String> {
        (*self != Self::Null).then(|| self.to_text())
    }

    /// `filled()`: anything but null and a string that is only whitespace (`trim()`'s).
    #[must_use]
    pub fn is_filled(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(_) => true,
            Self::Text(text) => !crate::support::strings::trim(text).is_empty(),
        }
    }

    /// `array_values(array_filter(array_map('trim', explode(',', (string) $value))))`: the
    /// comma-separated items, trimmed, without the falsy ones (`''` and `'0'`).
    #[must_use]
    pub fn to_list(&self) -> Vec<String> {
        self.to_text()
            .split(',')
            .map(crate::support::strings::trim)
            .filter(|item| !is_falsy(item))
            .map(str::to_owned)
            .collect()
    }

    /// `array_values(array_filter(explode(',', (string) $value)))`: as [`Value::to_list`], but each
    /// item kept as written.
    #[must_use]
    pub fn to_untrimmed_list(&self) -> Vec<String> {
        self.to_text()
            .split(',')
            .filter(|item| !is_falsy(item))
            .map(str::to_owned)
            .collect()
    }
}

/// Whether PHP reads the string as false: `''` and `'0'`.
#[must_use]
pub fn is_falsy(text: &str) -> bool {
    text.is_empty() || text == "0"
}

/// PHP's truthiness of a setting PHP keeps as `env()` returned it: `if (config('…'))`.
#[must_use]
pub fn is_truthy(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(value) => *value,
        serde_json::Value::String(text) => !is_falsy(text),
        serde_json::Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        serde_json::Value::Array(items) => !items.is_empty(),
        serde_json::Value::Object(_) => true,
    }
}

/// `\A(['"])(.*)\1\z`.
fn unquote(raw: &str) -> &str {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| raw.strip_prefix(quote)?.strip_suffix(quote))
        .filter(|inner| !inner.contains('\n'))
        .unwrap_or(raw)
}

/// A variable's raw value, or `None` when it isn't set.
type RawLookup<'a> = Box<dyn Fn(&str) -> Option<String> + 'a>;

/// The environment, read as `env()` reads it.
pub struct EnvValues<'a> {
    raw: RawLookup<'a>,
}

impl<'a> EnvValues<'a> {
    /// The application's environment: the framework's `Env`, which holds the overrides a test
    /// gives, and for a variable it reads as unset, the process's environment and then `.env`,
    /// where a blank, `null` or `empty` one is still set as far as PHP is concerned.
    #[must_use]
    pub fn new(env: &'a Env) -> Self {
        Self {
            raw: Box::new(move |key| raw_value(env, key)),
        }
    }

    /// Fixed variables, as a test or a cross-check gives them.
    #[must_use]
    pub fn from_vars(vars: HashMap<String, String>) -> EnvValues<'static> {
        EnvValues {
            raw: Box::new(move |key| vars.get(key).cloned()),
        }
    }

    /// [`EnvValues::from_vars`] from pairs, for a test.
    #[must_use]
    pub fn from_pairs(pairs: &[(&str, &str)]) -> EnvValues<'static> {
        Self::from_vars(
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    /// `env($key)`: `None` when the variable isn't set.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Value> {
        (self.raw)(key).map(|raw| Value::read(&raw))
    }

    /// `env($key, $default)`.
    #[must_use]
    pub fn value(&self, key: &str, default: impl Into<Value>) -> Value {
        self.get(key).unwrap_or_else(|| default.into())
    }

    /// `env($first, env($second, $default))`.
    #[must_use]
    pub fn first(&self, first: &str, second: &str, default: impl Into<Value>) -> Value {
        self.get(first).unwrap_or_else(|| self.value(second, default))
    }
}

/// A variable's raw value: the framework's reading, which holds a test's overrides, merged with
/// the process's environment or `.env`. A test's blank override is dropped by the framework, so it
/// reads as unset.
#[expect(
    clippy::disallowed_methods,
    reason = "what the config structs read the environment with"
)]
fn raw_value(env: &Env, key: &str) -> Option<String> {
    merge_raw(
        env.get::<String>(key),
        std::env::var(key).ok().or_else(|| dotenv_value(key)),
    )
}

/// The framework's reading wins when it differs from the source, as a test's override does;
/// otherwise the source keeps what the framework strips: quotes it removes, the blank it drops.
fn merge_raw(framework: Option<String>, source: Option<String>) -> Option<String> {
    match framework {
        Some(value) => Some(source.filter(|raw| unquote(raw) == value).unwrap_or(value)),
        None => source.filter(|raw| is_blank(unquote(raw))),
    }
}

/// What the framework reads as no value.
fn is_blank(value: &str) -> bool {
    value.is_empty()
        || ["null", "(null)", "empty", "(empty)"]
            .iter()
            .any(|word| value.eq_ignore_ascii_case(word))
}

/// `.env` in the working directory, read once. Only the variables the framework reads as no value
/// are taken from it, so a plain `KEY=value` reading is enough: `export`, comments and a quoted
/// value are understood, the first assignment wins.
fn dotenv_value(key: &str) -> Option<String> {
    static DOTENV: OnceLock<HashMap<String, String>> = OnceLock::new();

    DOTENV
        .get_or_init(|| {
            std::fs::read_to_string(Path::new(".env"))
                .map(|contents| parse_dotenv(&contents))
                .unwrap_or_default()
        })
        .get(key)
        .cloned()
}

fn parse_dotenv(contents: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();

    for line in contents.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=').filter(|_| !line.starts_with('#')) else {
            continue;
        };
        let value = value.trim();
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            Some('#') => "",
            _ => value.split(" #").next().unwrap_or_default().trim_end(),
        };
        vars.entry(key.trim().to_owned()).or_insert_with(|| value.to_owned());
    }

    vars
}

/// Replaces each section that mirrors a `config/*.php` file with the values PHP reads from the
/// same environment. Runs as a config file, after the derived sections are read.
///
/// # Panics
///
/// In production, on a Sentry DSN that doesn't parse: PHP's SDK refuses to start on it too, and
/// starting without it would leave the app with no error tracking unnoticed.
pub fn apply(config: &mut Config, env: &Env) {
    let env = EnvValues::new(env);
    if let Err(dsn) = super::sentry::Sentry::dsn(&env) {
        panic!("`SENTRY_LARAVEL_DSN` (or `SENTRY_DSN`) isn't a DSN Sentry can read: `{dsn}`");
    }

    config
        .set(super::accounts::Accounts::from_env_values(&env))
        .set(super::cashier::Cashier::from_env_values(&env))
        .set(super::oauth::OAuth::from_env_values(&env))
        .set(super::proxies::Proxies::from_env_values(&env))
        .set(super::sentry::Sentry::from_env_values(&env))
        .set(super::subscriptions::Subscriptions::from_env_values(&env))
        .set(super::achievements::Achievements::from_env_values(&env))
        .set(super::ai::AiCategorization::from_env_values(&env))
        .set(super::ai::AiSuggestions::from_env_values(&env))
        .set(super::ai::AiReports::from_env_values(&env))
        .set(super::ai::AiProviders::from_env_values(&env))
        .set(super::ai::TypeSafe::from_env_values(&env))
        .set(super::ai_import_mapping::AiImportMapping::from_env_values(&env))
        .set(super::ai_monthly_summary::AiMonthlySummary::from_env_values(&env))
        .set(super::assets::Assets::from_env_values(&env))
        .set(super::full_import::FullImport::from_env_values(&env))
        .set(super::mail::DripFrom::from_env_values(&env))
        .set(super::mail::DripEmails::from_env_values(&env))
        .set(super::mail::ReportRecipients::from_env_values(&env))
        .set(super::mail::NewsletterSenders::from_env_values(&env))
        .set(super::monthly_summary::MonthlySummary::from_env_values(&env))
        .set(super::passwords::PasswordTimeout::from_env_values(&env))
        .set(super::redis::RedisKeys::from_env_values(&env))
        .set(super::registration::Registration::from_env_values(&env))
        .set(super::services::Services::from_env_values(&env))
        .set(super::services::EnableBanking::from_env_values(&env))
        .set(super::services::Resend::from_env_values(&env))
        .set(super::telemetry::Telemetry::from_env_values(&env))
        .set(super::widgets::Widgets::from_env_values(&env));

    apply_app(&mut config.app, &env);
    apply_session_cookie(&mut config.session, &env);
}

/// `app.name` and `app.url`, the address without its trailing slash as the framework keeps it.
///
/// The framework's own messages stay in English whatever `APP_LOCALE` says: the app translates them
/// itself, recognizing each by its English text (`http::validation_errors`).
pub fn apply_app(app: &mut laravel::config::app::App, env: &EnvValues) {
    app.name = env.value("APP_NAME", "Laravel").to_text();
    app.url = env
        .value("APP_URL", "http://localhost")
        .to_text()
        .trim_end_matches('/')
        .to_owned();
    DEFAULT_LANGUAGE.clone_into(&mut app.locale);
    DEFAULT_LANGUAGE.clone_into(&mut app.fallback_locale);
}

/// `session.domain`, `session.secure` and `session.same_site`, as Symfony's `Cookie` takes them:
/// a falsy domain (`''`, `'0'`) sets none, a secure flag is any truthy value (`(bool)`) and an
/// unset one decides from the scheme. The framework validates these variables before this runs,
/// so a `SESSION_SECURE_COOKIE` that isn't a boolean to it (`abc`, `2`) or a `SameSite` other than
/// `lax`, `strict` and `none` still stops the app from starting; PHP refuses the last one too.
pub fn apply_session_cookie(session: &mut laravel::config::session::Session, env: &EnvValues) {
    session.domain = env
        .get("SESSION_DOMAIN")
        .and_then(|domain| domain.to_optional_text())
        .filter(|domain| !domain.is_empty() && domain != "0");
    session.secure = env
        .get("SESSION_SECURE_COOKIE")
        .filter(|secure| *secure != Value::Null)
        .map(|secure| secure.to_bool());
    session.same_site = match env
        .value("SESSION_SAME_SITE", "lax")
        .to_text()
        .to_ascii_lowercase()
        .as_str()
    {
        "strict" => SameSite::Strict,
        "none" => SameSite::None,
        "lax" | "" => SameSite::Lax,
        _ => session.same_site,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values_as_php_env_does() {
        for (raw, expected) in [
            ("", Value::Text(String::new())),
            ("NULL", Value::Null),
            ("(null)", Value::Null),
            ("Empty", Value::Text(String::new())),
            ("TRUE", Value::Bool(true)),
            ("(false)", Value::Bool(false)),
            ("on", Value::Text("on".to_owned())),
            ("\"true\"", Value::Text("true".to_owned())),
            ("'a b'", Value::Text("a b".to_owned())),
            ("\"a\nb\"", Value::Text("\"a\nb\"".to_owned())),
        ] {
            assert_eq!(Value::read(raw), expected, "{raw:?}");
        }
    }

    #[test]
    fn keeps_the_frameworks_messages_in_english() {
        let env = Env::from_iter([("APP_LOCALE", "es"), ("APP_FALLBACK_LOCALE", "es")]);
        let mut app = laravel::config::app::App::from_env(&env);
        apply_app(&mut app, &EnvValues::from_pairs(&[]));

        assert_eq!((app.locale.as_str(), app.fallback_locale.as_str()), ("en", "en"));
    }

    #[test]
    fn keeps_what_the_framework_strips_from_the_source() {
        let merged = |framework: Option<&str>, source: Option<&str>| {
            merge_raw(framework.map(str::to_owned), source.map(str::to_owned))
        };

        assert_eq!(merged(None, Some("")).as_deref(), Some(""));
        assert_eq!(merged(None, Some("'(null)'")).as_deref(), Some("'(null)'"));
        assert_eq!(merged(None, Some("set")), None);
        assert_eq!(merged(Some("true"), Some("\"true\"")).as_deref(), Some("\"true\""));
        assert_eq!(merged(Some("override"), Some("")).as_deref(), Some("override"));
        assert_eq!(merged(None, None), None);
    }

    #[test]
    fn reads_the_blank_variables_of_a_dotenv_file() {
        let vars =
            parse_dotenv("# A=1\nexport BLANK=\nQUOTED=\"\"\nWORD=null # unset\nCOMMENTED= # none\nBLANK=again\n");

        assert_eq!(vars.get("BLANK").map(String::as_str), Some(""));
        assert_eq!(vars.get("QUOTED").map(String::as_str), Some(""));
        assert_eq!(vars.get("WORD").map(String::as_str), Some("null"));
        assert_eq!(vars.get("COMMENTED").map(String::as_str), Some(""));
        assert_eq!(vars.get("# A"), None);
    }
}
