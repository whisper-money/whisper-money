use laravel::config::Section;

use crate::config::php_env::PhpEnv;

use crate::parity;

/// `config/ai_monthly_summary.php`: the model that writes the analysis opening a reader's monthly
/// summary, and how hard the send tries to reach it.
#[derive(Clone, Debug, Section)]
pub struct AiMonthlySummary {
    /// `ai_monthly_summary.enabled`: off, no model is asked about anyone and the email drops the
    /// analysis block, unless one was already written.
    // @parity config:ai_monthly_summary.enabled
    pub enabled: bool,
    /// `ai_monthly_summary.provider`: a laravel/ai provider name. `AI_PROVIDER` is the shared fallback.
    // @parity config:ai_monthly_summary.provider
    pub provider: String,
    // @parity config:ai_monthly_summary.model
    pub model: String,
    /// Seconds one attempt waits for the model.
    // @parity config:ai_monthly_summary.timeout
    pub timeout: i64,
    /// Attempts inside one send, with a growing pause between them.
    // @parity config:ai_monthly_summary.attempts
    pub attempts: i64,
    /// The longest analysis kept, ellipsis included.
    // @parity config:ai_monthly_summary.max_length
    pub max_length: i64,
}

impl AiMonthlySummary {
    /// `config/ai_monthly_summary.php`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        Self {
            enabled: env.value("AI_MONTHLY_SUMMARY_ENABLED", true).to_bool(),
            provider: env
                .first("AI_MONTHLY_SUMMARY_PROVIDER", "AI_PROVIDER", "gemini")
                .to_text(),
            model: env.value("AI_MONTHLY_SUMMARY_MODEL", "gemini-flash-latest").to_text(),
            timeout: env.value("AI_MONTHLY_SUMMARY_TIMEOUT", "30").to_int(),
            attempts: env.value("AI_MONTHLY_SUMMARY_ATTEMPTS", "3").to_int(),
            max_length: env.value("AI_MONTHLY_SUMMARY_MAX_LENGTH", "900").to_int(),
        }
    }

    /// `AnalysisWriter::enabled()`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn enabled() -> laravel::Result<bool> {
        let enabled = laravel::config().section::<Self>().enabled;

        parity::config("ai_monthly_summary.enabled", || enabled).await
    }

    /// The section as a PHP test may have changed it.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let config = laravel::config().section::<Self>().clone();

        Ok(Self {
            enabled: parity::config("ai_monthly_summary.enabled", || config.enabled).await?,
            provider: parity::config("ai_monthly_summary.provider", || config.provider).await?,
            model: parity::config("ai_monthly_summary.model", || config.model).await?,
            timeout: parity::config("ai_monthly_summary.timeout", || config.timeout).await?,
            attempts: parity::config("ai_monthly_summary.attempts", || config.attempts).await?,
            max_length: parity::config("ai_monthly_summary.max_length", || config.max_length).await?,
        })
    }
}
