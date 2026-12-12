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
}

/// `config/ai_suggestions.php`, so far its consent version and the token thresholds the rules
/// learned from corrections use; the rule suggestion settings come with them.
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
}

impl AiSuggestions {
    /// `ai_suggestions.consent_version`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn consent_version() -> laravel::Result<String> {
        let version = laravel::config().section::<Self>().consent_version.clone();

        parity::config("ai_suggestions.consent_version", || version).await
    }
}

/// `ai.providers.*`: where each model provider is reached and with which key, as laravel/ai's
/// default `config/ai.php` reads them. Only Gemini, the provider every AI feature defaults to, has a
/// client yet ([`crate::services::ai::client`]).
#[derive(Clone, Debug, Section)]
pub struct AiProviders {
    #[env("GEMINI_API_KEY")]
    pub gemini_key: Option<String>,
    #[env("GEMINI_URL", default = "https://generativelanguage.googleapis.com/v1beta/")]
    pub gemini_url: String,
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
