//! The AI settings: `config/ai_categorization.php`, the consent half of `config/ai_suggestions.php`
//! and the provider credentials laravel/ai reads from its own `config/ai.php` (the package default:
//! the app doesn't publish one).

use crate::config::env_values::EnvValues;
use crate::parity;

/// `config/ai_categorization.php`: who gets their transactions categorized by the model, with which
/// provider and model, and how sure it must be.
#[derive(Clone, Debug)]
pub struct AiCategorization {
    /// `ai_categorization.enabled`: the kill switch, independent of plans and consents.
    // @parity config:ai_categorization.enabled
    pub enabled: bool,
    /// `ai_categorization.provider`: a laravel/ai provider name. `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_categorization.provider
    pub provider: String,
    // @parity config:ai_categorization.model
    pub model: String,
    /// `ai_categorization.jev_ratio`: the share of transactions sent to TypeSafe AI's Jev instead.
    // @parity config:ai_categorization.jev_ratio
    pub jev_ratio: f64,
    // @parity config:ai_categorization.jev_unambiguous_threshold
    pub jev_unambiguous_threshold: f64,
    /// The confidence a category needs to be applied to one transaction.
    // @parity config:ai_categorization.label_confidence
    pub label_confidence: f64,
    /// The higher confidence it needs to become an automation rule.
    // @parity config:ai_categorization.rule_confidence
    pub rule_confidence: f64,
    // @parity config:ai_categorization.recurring_kind_confidence
    pub recurring_kind_confidence: f64,
    /// How many transactions go to the model in one request.
    // @parity config:ai_categorization.group_batch_size
    pub group_batch_size: i64,
    /// The queue the categorization jobs run on.
    // @parity config:ai_categorization.queue
    pub queue: String,
    /// Minutes before a categorization the provider turned away is tried again.
    // @parity config:ai_categorization.retry_delay
    pub retry_delay: i64,
}

impl AiCategorization {
    /// `config/ai_categorization.php`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            enabled: env.value("AI_CATEGORIZATION_ENABLED", true).to_bool(),
            provider: env
                .first("AI_CATEGORIZATION_PROVIDER", "AI_PROVIDER", "gemini")
                .to_text(),
            model: env.value("AI_CATEGORIZATION_MODEL", "gemini-flash-latest").to_text(),
            jev_ratio: env.value("AI_CATEGORIZATION_JEV_RATIO", "0").to_float(),
            jev_unambiguous_threshold: env
                .value("AI_CATEGORIZATION_JEV_UNAMBIGUOUS_THRESHOLD", "0.5")
                .to_float(),
            label_confidence: env.value("AI_CATEGORIZATION_LABEL_CONFIDENCE", "0.7").to_float(),
            rule_confidence: env.value("AI_CATEGORIZATION_RULE_CONFIDENCE", "0.85").to_float(),
            recurring_kind_confidence: env
                .value("AI_CATEGORIZATION_RECURRING_KIND_CONFIDENCE", "0.7")
                .to_float(),
            group_batch_size: env.value("AI_CATEGORIZATION_GROUP_BATCH_SIZE", "50").to_int(),
            queue: env.value("AI_CATEGORIZATION_QUEUE", "ai").to_text(),
            retry_delay: env.value("AI_CATEGORIZATION_RETRY_DELAY", "10").to_int(),
        }
    }

    /// `ai_categorization.enabled`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn enabled() -> laravel::Result<bool> {
        let enabled = laravel::config().section::<Self>().enabled;

        parity::config("ai_categorization.enabled", || enabled).await
    }

    /// `ai_categorization.queue`, with a PHP test's override when the test hooks are on.
    ///
    /// A falsy queue (`''`, `'0'`) is the connection's own, as `DatabaseQueue::getQueue()` takes it.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn queue() -> laravel::Result<String> {
        let config = laravel::config();
        let queue = config.section::<Self>().queue.clone();
        let queue: String = parity::config("ai_categorization.queue", || queue).await?;

        if queue.is_empty() || queue == "0" {
            let connection = &config.queue.default;
            return Ok(config
                .queue
                .connections
                .get(connection)
                .map_or(crate::queue::DEFAULT, |connection| connection.queue())
                .to_owned());
        }

        Ok(queue)
    }

    /// `ai_categorization.recurring_kind_confidence`, with a PHP test's override when the test hooks
    /// are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn recurring_kind_confidence() -> laravel::Result<f64> {
        let confidence = laravel::config().section::<Self>().recurring_kind_confidence;

        parity::config("ai_categorization.recurring_kind_confidence", || confidence).await
    }
}

/// `config/ai_suggestions.php`: the consent version, how rule suggestions are drafted and how the
/// review screen shows them.
#[derive(Clone, Debug)]
pub struct AiSuggestions {
    /// `ai_suggestions.consent_version`: the version of the consent copy. Bumping it retires every
    /// consent given to an older one, so users are asked again.
    // @parity config:ai_suggestions.consent_version
    pub consent_version: String,
    /// `ai_suggestions.noise_token_fraction`: a token in more than this share of a user's
    /// descriptions is noise, too common to key a rule on.
    // @parity config:ai_suggestions.noise_token_fraction
    pub noise_token_fraction: f64,
    /// `ai_suggestions.overbroad_fraction`: a description rule matching more than this share of
    /// the user's uncategorized transactions is too broad to learn.
    // @parity config:ai_suggestions.overbroad_fraction
    pub overbroad_fraction: f64,
    /// `ai_suggestions.provider`: the laravel/ai provider the suggestions are drafted by.
    /// `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_suggestions.provider
    pub provider: String,
    // @parity config:ai_suggestions.model
    pub model: String,
    /// `ai_suggestions.min_group_count`: how many transactions a group, and a suggested rule's
    /// matches, need at least.
    // @parity config:ai_suggestions.min_group_count
    pub min_group_count: i64,
    /// `ai_suggestions.max_groups_sent`: the largest groups sent to the model, at most.
    // @parity config:ai_suggestions.max_groups_sent
    pub max_groups_sent: i64,
    /// `ai_suggestions.group_batch_size`: the groups sent in one prompt.
    // @parity config:ai_suggestions.group_batch_size
    pub group_batch_size: i64,
    /// `ai_suggestions.confidence_floor`: a suggestion the model is less sure of is dropped.
    // @parity config:ai_suggestions.confidence_floor
    pub confidence_floor: f64,
    /// `ai_suggestions.auto_select_confidence`: a shown suggestion this sure is pre-selected.
    // @parity config:ai_suggestions.auto_select_confidence
    pub auto_select_confidence: f64,
    /// `ai_suggestions.min_match_count`: a suggestion card whose rule would match fewer of the
    /// user's uncategorized transactions is hidden.
    // @parity config:ai_suggestions.min_match_count
    pub min_match_count: i64,
    /// `ai_suggestions.eligibility_min_transactions`: the transactions a user needs before
    /// suggestions are offered.
    // @parity config:ai_suggestions.eligibility_min_transactions
    pub eligibility_min_transactions: i64,
    /// `ai_suggestions.throttle_days`: how long a completed run holds off the next one.
    // @parity config:ai_suggestions.throttle_days
    pub throttle_days: i64,
    /// `ai_suggestions.report.weeks`: the weekly cohorts the AI cohort report shows.
    // @parity config:ai_suggestions.report.weeks
    pub report_weeks: i64,
    /// `ai_suggestions.report.excluded_emails`: accounts left out of the cohort report's figures,
    /// such as staff testing the feature.
    // @parity config:ai_suggestions.report.excluded_emails
    pub report_excluded_emails: Vec<String>,
}

impl AiSuggestions {
    /// `config/ai_suggestions.php`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            consent_version: env.value("AI_SUGGESTIONS_CONSENT_VERSION", "1").to_text(),
            noise_token_fraction: env.value("AI_SUGGESTIONS_NOISE_FRACTION", "0.02").to_float(),
            overbroad_fraction: env.value("AI_SUGGESTIONS_OVERBROAD_FRACTION", "0.4").to_float(),
            provider: env.first("AI_SUGGESTIONS_PROVIDER", "AI_PROVIDER", "gemini").to_text(),
            model: env.value("AI_SUGGESTIONS_MODEL", "gemini-flash-latest").to_text(),
            min_group_count: env.value("AI_SUGGESTIONS_MIN_GROUP_COUNT", "2").to_int(),
            max_groups_sent: env.value("AI_SUGGESTIONS_MAX_GROUPS", "500").to_int(),
            group_batch_size: env.value("AI_SUGGESTIONS_GROUP_BATCH_SIZE", "50").to_int(),
            confidence_floor: env.value("AI_SUGGESTIONS_CONFIDENCE_FLOOR", "0.3").to_float(),
            auto_select_confidence: env.value("AI_SUGGESTIONS_AUTO_SELECT", "0.6").to_float(),
            min_match_count: env.value("AI_SUGGESTIONS_MIN_MATCH_COUNT", "10").to_int(),
            eligibility_min_transactions: env.value("AI_SUGGESTIONS_MIN_TRANSACTIONS", "40").to_int(),
            throttle_days: env.value("AI_SUGGESTIONS_THROTTLE_DAYS", "30").to_int(),
            report_weeks: env.value("AI_SUGGESTIONS_REPORT_WEEKS", "16").to_int(),
            report_excluded_emails: env.value("AI_SUGGESTIONS_REPORT_EXCLUDED_EMAILS", "").to_list(),
        }
    }

    /// `ai_suggestions.consent_version`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn consent_version() -> laravel::Result<String> {
        Self::overridable("ai_suggestions.consent_version", |config| {
            config.consent_version.clone()
        })
        .await
    }

    /// `ai_suggestions.eligibility_min_transactions`, with a PHP test's override.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn eligibility_min_transactions() -> laravel::Result<i64> {
        Self::overridable("ai_suggestions.eligibility_min_transactions", |config| {
            config.eligibility_min_transactions
        })
        .await
    }

    /// `ai_suggestions.min_match_count`, with a PHP test's override.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn min_match_count() -> laravel::Result<i64> {
        Self::overridable("ai_suggestions.min_match_count", |config| config.min_match_count).await
    }

    /// `ai_suggestions.auto_select_confidence`, with a PHP test's override.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn auto_select_confidence() -> laravel::Result<f64> {
        Self::overridable("ai_suggestions.auto_select_confidence", |config| {
            config.auto_select_confidence
        })
        .await
    }

    /// `ai_suggestions.report.weeks`, with a PHP test's override.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn report_weeks() -> laravel::Result<i64> {
        Self::overridable("ai_suggestions.report.weeks", |config| config.report_weeks).await
    }

    /// `ai_suggestions.report.excluded_emails`, with a PHP test's override.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn report_excluded_emails() -> laravel::Result<Vec<String>> {
        Self::overridable("ai_suggestions.report.excluded_emails", |config| {
            config.report_excluded_emails.clone()
        })
        .await
    }

    async fn overridable<T: serde::de::DeserializeOwned>(
        key: &'static str,
        read: impl FnOnce(&Self) -> T,
    ) -> laravel::Result<T> {
        let value = read(laravel::config().section::<Self>());

        parity::config(key, || value).await
    }
}

/// `config/ai_reports.php`: the model that writes the summary opening the scheduled stats reports.
#[derive(Clone, Debug)]
pub struct AiReports {
    /// `ai_reports.provider`: a laravel/ai provider name. `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_reports.provider
    pub provider: String,
    // @parity config:ai_reports.model
    pub model: String,
    /// Seconds the summary may take before the report goes out without it.
    // @parity config:ai_reports.timeout
    pub timeout: i64,
}

impl AiReports {
    /// `config/ai_reports.php`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            provider: env.first("AI_REPORTS_PROVIDER", "AI_PROVIDER", "gemini").to_text(),
            model: env.value("AI_REPORTS_MODEL", "gemini-flash-latest").to_text(),
            timeout: env.value("AI_REPORTS_TIMEOUT", "30").to_int(),
        }
    }
}

/// `ai.providers.*`: where each model provider is reached and with which key, as laravel/ai's
/// default `config/ai.php` reads them, for the providers [`crate::services::ai::client`] speaks:
/// Gemini, the default, and Ollama and an OpenAI-compatible endpoint for local or self-chosen models.
#[derive(Clone, Debug)]
pub struct AiProviders {
    pub gemini_key: Option<String>,
    pub gemini_url: String,
    /// Sent as a bearer token when set: only an authenticating proxy in front of Ollama needs one.
    pub ollama_key: Option<String>,
    pub ollama_url: String,
    /// Sent as a bearer token when set.
    pub openai_compatible_key: Option<String>,
    /// The endpoint's versioned root, such as `https://api.orcarouter.ai/v1`: required, there is no
    /// default to fall back on.
    pub openai_compatible_url: Option<String>,
}

impl AiProviders {
    /// laravel/ai's `config/ai.php`. Ollama's key defaults to `''`, which, as any key that isn't
    /// `filled()`, sends no token.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        let optional = |key| env.get(key).and_then(|value| value.to_optional_text());
        // A null URL falls back to the gateway's own, as `$config['url'] ?? …` does.
        let url = |key, default: &str| {
            env.value(key, default)
                .to_optional_text()
                .unwrap_or_else(|| default.to_owned())
        };

        Self {
            gemini_key: optional("GEMINI_API_KEY"),
            gemini_url: url("GEMINI_URL", "https://generativelanguage.googleapis.com/v1beta/"),
            ollama_key: env.value("OLLAMA_API_KEY", "").to_optional_text(),
            ollama_url: url("OLLAMA_URL", "http://localhost:11434"),
            openai_compatible_key: optional("OPENAI_COMPATIBLE_API_KEY"),
            openai_compatible_url: optional("OPENAI_COMPATIBLE_URL"),
        }
    }
}

/// `services.typesafe`: TypeSafe AI's Jev, the other categorization backend, which gets the share
/// of transactions `ai_categorization.jev_ratio` sets once there is a key.
#[derive(Clone, Debug)]
pub struct TypeSafe {
    // @parity config:services.typesafe.key
    pub key: Option<String>,
    // @parity config:services.typesafe.model
    pub model: String,
    /// `services.typesafe.concurrency`: requests in flight at once. Jev allows 40 a second and
    /// answers in ~0.3s, so 20 keeps a large batch under the limit.
    // @parity config:services.typesafe.concurrency
    pub concurrency: i64,
    /// `filled(env('TYPESAFE_API_KEY'))`.
    pub has_key: bool,
}

impl TypeSafe {
    /// `services.typesafe`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            key: env.get("TYPESAFE_API_KEY").and_then(|key| key.to_optional_text()),
            model: env.value("TYPESAFE_MODEL", "jev-latest").to_text(),
            concurrency: env.value("TYPESAFE_CONCURRENCY", "20").to_int(),
            has_key: env.get("TYPESAFE_API_KEY").is_some_and(|key| key.is_filled()),
        }
    }

    /// `services.typesafe.key`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn key() -> laravel::Result<Option<String>> {
        let key = laravel::config().section::<Self>().key.clone();

        parity::config("services.typesafe.key", || key).await
    }

    /// `services.typesafe.enabled`: TypeSafe AI is reachable only with a key. With a PHP test's
    /// override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    // @parity config:services.typesafe.enabled
    pub async fn enabled() -> laravel::Result<bool> {
        let has_key = laravel::config().section::<Self>().has_key;

        parity::config("services.typesafe.enabled", || has_key).await
    }
}
