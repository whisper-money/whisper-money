use laravel::config::Section;

use crate::parity;

/// `config/ai_monthly_summary.php`, so far its kill switch: the model that writes the analysis is
/// AI work still to port (D5).
#[derive(Clone, Debug, Section)]
pub struct AiMonthlySummary {
    /// `ai_monthly_summary.enabled`: off, no model is asked about anyone and the email drops the
    /// analysis block, unless one was already written.
    // @parity config:ai_monthly_summary.enabled
    #[env("AI_MONTHLY_SUMMARY_ENABLED", default = true)]
    pub enabled: bool,
}

impl AiMonthlySummary {
    /// `AnalysisWriter::enabled()`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn enabled() -> laravel::Result<bool> {
        let enabled = laravel::config().section::<Self>().enabled;

        parity::config("ai_monthly_summary.enabled", || enabled).await
    }
}
