//! The AI settings: `config/ai_categorization.php`, the consent half of `config/ai_suggestions.php`
//! and the provider credentials laravel/ai reads from its own `config/ai.php` (the package default:
//! the app doesn't publish one).

use laravel::config::Section;

use crate::parity;

/// `config/ai_categorization.php`: who gets their transactions categorized by the model, with which
/// provider and model, and how sure it must be.
#[derive(Clone, Debug, Section)]
pub struct AiCategorization {
    /// `ai_categorization.enabled`: the kill switch, independent of plans and consents.
    // @parity config:ai_categorization.enabled
    #[env("AI_CATEGORIZATION_ENABLED", default = true)]
    pub enabled: bool,
    /// `ai_categorization.provider`: a laravel/ai provider name. `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_categorization.provider
    #[env(with = categorization_provider, default = "gemini")]
    pub provider: String,
    // @parity config:ai_categorization.model
    #[env("AI_CATEGORIZATION_MODEL", default = "gemini-flash-latest")]
    pub model: String,
    /// `ai_categorization.jev_ratio`: the share of transactions sent to TypeSafe AI's Jev instead.
    // @parity config:ai_categorization.jev_ratio
    #[env("AI_CATEGORIZATION_JEV_RATIO", default = 0.0)]
    pub jev_ratio: f64,
    // @parity config:ai_categorization.jev_unambiguous_threshold
    #[env("AI_CATEGORIZATION_JEV_UNAMBIGUOUS_THRESHOLD", default = 0.5)]
    pub jev_unambiguous_threshold: f64,
    /// The confidence a category needs to be applied to one transaction.
    // @parity config:ai_categorization.label_confidence
    #[env("AI_CATEGORIZATION_LABEL_CONFIDENCE", default = 0.7)]
    pub label_confidence: f64,
    /// The higher confidence it needs to become an automation rule.
    // @parity config:ai_categorization.rule_confidence
    #[env("AI_CATEGORIZATION_RULE_CONFIDENCE", default = 0.85)]
    pub rule_confidence: f64,
    // @parity config:ai_categorization.recurring_kind_confidence
    #[env("AI_CATEGORIZATION_RECURRING_KIND_CONFIDENCE", default = 0.7)]
    pub recurring_kind_confidence: f64,
    /// How many transactions go to the model in one request.
    // @parity config:ai_categorization.group_batch_size
    #[env("AI_CATEGORIZATION_GROUP_BATCH_SIZE", default = 50)]
    pub group_batch_size: i64,
    /// The queue the categorization jobs run on.
    // @parity config:ai_categorization.queue
    #[env("AI_CATEGORIZATION_QUEUE", default = "ai")]
    pub queue: String,
    /// Minutes before a categorization the provider turned away is tried again.
    // @parity config:ai_categorization.retry_delay
    #[env("AI_CATEGORIZATION_RETRY_DELAY", default = 10)]
    pub retry_delay: i64,
}

fn categorization_provider(env: &laravel::config::Env) -> Option<String> {
    env.get::<String>("AI_CATEGORIZATION_PROVIDER")
        .or_else(|| env.get::<String>("AI_PROVIDER"))
}

fn suggestions_provider(env: &laravel::config::Env) -> Option<String> {
    env.get::<String>("AI_SUGGESTIONS_PROVIDER")
        .or_else(|| env.get::<String>("AI_PROVIDER"))
}

impl AiCategorization {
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
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn queue() -> laravel::Result<String> {
        let queue = laravel::config().section::<Self>().queue.clone();

        parity::config("ai_categorization.queue", || queue).await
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
#[derive(Clone, Debug, Section)]
pub struct AiSuggestions {
    /// `ai_suggestions.consent_version`: the version of the consent copy. Bumping it retires every
    /// consent given to an older one, so users are asked again.
    // @parity config:ai_suggestions.consent_version
    #[env("AI_SUGGESTIONS_CONSENT_VERSION", default = "1")]
    pub consent_version: String,
    /// `ai_suggestions.noise_token_fraction`: a token in more than this share of a user's
    /// descriptions is noise, too common to key a rule on.
    // @parity config:ai_suggestions.noise_token_fraction
    #[env("AI_SUGGESTIONS_NOISE_FRACTION", default = 0.02)]
    pub noise_token_fraction: f64,
    /// `ai_suggestions.overbroad_fraction`: a description rule matching more than this share of
    /// the user's uncategorized transactions is too broad to learn.
    // @parity config:ai_suggestions.overbroad_fraction
    #[env("AI_SUGGESTIONS_OVERBROAD_FRACTION", default = 0.4)]
    pub overbroad_fraction: f64,
    /// `ai_suggestions.provider`: the laravel/ai provider the suggestions are drafted by.
    /// `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_suggestions.provider
    #[env(with = suggestions_provider, default = "gemini")]
    pub provider: String,
    // @parity config:ai_suggestions.model
    #[env("AI_SUGGESTIONS_MODEL", default = "gemini-flash-latest")]
    pub model: String,
    /// `ai_suggestions.min_group_count`: how many transactions a group, and a suggested rule's
    /// matches, need at least.
    // @parity config:ai_suggestions.min_group_count
    #[env("AI_SUGGESTIONS_MIN_GROUP_COUNT", default = 2)]
    pub min_group_count: i64,
    /// `ai_suggestions.max_groups_sent`: the largest groups sent to the model, at most.
    // @parity config:ai_suggestions.max_groups_sent
    #[env("AI_SUGGESTIONS_MAX_GROUPS", default = 500)]
    pub max_groups_sent: i64,
    /// `ai_suggestions.group_batch_size`: the groups sent in one prompt.
    // @parity config:ai_suggestions.group_batch_size
    #[env("AI_SUGGESTIONS_GROUP_BATCH_SIZE", default = 50)]
    pub group_batch_size: i64,
    /// `ai_suggestions.confidence_floor`: a suggestion the model is less sure of is dropped.
    // @parity config:ai_suggestions.confidence_floor
    #[env("AI_SUGGESTIONS_CONFIDENCE_FLOOR", default = 0.3)]
    pub confidence_floor: f64,
    /// `ai_suggestions.auto_select_confidence`: a shown suggestion this sure is pre-selected.
    // @parity config:ai_suggestions.auto_select_confidence
    #[env("AI_SUGGESTIONS_AUTO_SELECT", default = 0.6)]
    pub auto_select_confidence: f64,
    /// `ai_suggestions.min_match_count`: a suggestion card whose rule would match fewer of the
    /// user's uncategorized transactions is hidden.
    // @parity config:ai_suggestions.min_match_count
    #[env("AI_SUGGESTIONS_MIN_MATCH_COUNT", default = 10)]
    pub min_match_count: i64,
    /// `ai_suggestions.eligibility_min_transactions`: the transactions a user needs before
    /// suggestions are offered.
    // @parity config:ai_suggestions.eligibility_min_transactions
    #[env("AI_SUGGESTIONS_MIN_TRANSACTIONS", default = 40)]
    pub eligibility_min_transactions: i64,
    /// `ai_suggestions.throttle_days`: how long a completed run holds off the next one.
    // @parity config:ai_suggestions.throttle_days
    #[env("AI_SUGGESTIONS_THROTTLE_DAYS", default = 30)]
    pub throttle_days: i64,
    /// `ai_suggestions.report.weeks`: the weekly cohorts the AI cohort report shows.
    // @parity config:ai_suggestions.report.weeks
    #[env("AI_SUGGESTIONS_REPORT_WEEKS", default = 16)]
    pub report_weeks: i64,
    /// `ai_suggestions.report.excluded_emails`: accounts left out of the cohort report's figures,
    /// such as staff testing the feature.
    // @parity config:ai_suggestions.report.excluded_emails
    #[env(with = report_excluded_emails, default = Vec::new())]
    pub report_excluded_emails: Vec<String>,
}

/// `AI_SUGGESTIONS_REPORT_EXCLUDED_EMAILS`, comma-separated, each trimmed and blanks dropped.
fn report_excluded_emails(env: &laravel::config::Env) -> Option<Vec<String>> {
    env.get::<String>("AI_SUGGESTIONS_REPORT_EXCLUDED_EMAILS")
        .map(|emails| {
            emails
                .split(',')
                .map(|email| crate::support::php_str::trim(email).to_owned())
                .filter(|email| !email.is_empty())
                .collect()
        })
}

impl AiSuggestions {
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
#[derive(Clone, Debug, Section)]
pub struct AiReports {
    /// `ai_reports.provider`: a laravel/ai provider name. `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_reports.provider
    #[env(with = reports_provider, default = "gemini")]
    pub provider: String,
    // @parity config:ai_reports.model
    #[env("AI_REPORTS_MODEL", default = "gemini-flash-latest")]
    pub model: String,
    /// Seconds the summary may take before the report goes out without it.
    // @parity config:ai_reports.timeout
    #[env("AI_REPORTS_TIMEOUT", default = 30)]
    pub timeout: i64,
}

fn reports_provider(env: &laravel::config::Env) -> Option<String> {
    env.get::<String>("AI_REPORTS_PROVIDER")
        .or_else(|| env.get::<String>("AI_PROVIDER"))
}

/// `ai.providers.*`: where each model provider is reached and with which key, as laravel/ai's
/// default `config/ai.php` reads them, for the providers [`crate::services::ai::client`] speaks:
/// Gemini, the default, and Ollama and an OpenAI-compatible endpoint for local or self-chosen models.
#[derive(Clone, Debug, Section)]
pub struct AiProviders {
    #[env("GEMINI_API_KEY")]
    pub gemini_key: Option<String>,
    #[env("GEMINI_URL", default = "https://generativelanguage.googleapis.com/v1beta/")]
    pub gemini_url: String,
    /// Sent as a bearer token when set: only an authenticating proxy in front of Ollama needs one.
    #[env("OLLAMA_API_KEY")]
    pub ollama_key: Option<String>,
    #[env("OLLAMA_URL", default = "http://localhost:11434")]
    pub ollama_url: String,
    /// Sent as a bearer token when set.
    #[env("OPENAI_COMPATIBLE_API_KEY")]
    pub openai_compatible_key: Option<String>,
    /// The endpoint's versioned root, such as `https://api.orcarouter.ai/v1`: required, there is no
    /// default to fall back on.
    #[env("OPENAI_COMPATIBLE_URL")]
    pub openai_compatible_url: Option<String>,
}

/// `services.typesafe`: TypeSafe AI's Jev, the other categorization backend, which gets the share
/// of transactions `ai_categorization.jev_ratio` sets once there is a key.
#[derive(Clone, Debug, Section)]
pub struct TypeSafe {
    // @parity config:services.typesafe.key
    #[env("TYPESAFE_API_KEY")]
    pub key: Option<String>,
    // @parity config:services.typesafe.model
    #[env("TYPESAFE_MODEL", default = "jev-latest")]
    pub model: String,
    /// `services.typesafe.concurrency`: requests in flight at once. Jev allows 40 a second and
    /// answers in ~0.3s, so 20 keeps a large batch under the limit.
    // @parity config:services.typesafe.concurrency
    #[env("TYPESAFE_CONCURRENCY", default = 20)]
    pub concurrency: i64,
}

impl TypeSafe {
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
        let has_key = laravel::config()
            .section::<Self>()
            .key
            .as_deref()
            .is_some_and(|key| !key.trim().is_empty());

        parity::config("services.typesafe.enabled", || has_key).await
    }
}
