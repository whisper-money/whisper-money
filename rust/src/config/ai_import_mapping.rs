use laravel::config::Section;

use crate::parity;

/// `config/ai_import_mapping.php`: when the AI may suggest a file's column mapping (also only with
/// a TypeSafe AI key, [`crate::config::ai::TypeSafe::enabled`]), how sure it must be, how long the
/// user waits for it, and how its answers and failures are kept.
#[derive(Clone, Debug, Section)]
pub struct AiImportMapping {
    /// `ai_import_mapping.enabled`: the master switch.
    // @parity config:ai_import_mapping.enabled
    #[env("AI_IMPORT_MAPPING_ENABLED", default = true)]
    pub enabled: bool,
    /// `ai_import_mapping.free_users_enabled`: off, only Pro users get suggestions.
    // @parity config:ai_import_mapping.free_users_enabled
    #[env("AI_IMPORT_MAPPING_FREE_USERS_ENABLED", default = true)]
    pub free_users_enabled: bool,
    /// `ai_import_mapping.min_confidence`: a field answered less surely comes back unmapped.
    // @parity config:ai_import_mapping.min_confidence
    #[env("AI_IMPORT_MAPPING_MIN_CONFIDENCE", default = 0.5)]
    pub min_confidence: f64,
    /// `ai_import_mapping.attempts`: the tries a suggestion gets, the first included.
    // @parity config:ai_import_mapping.attempts
    #[env("AI_IMPORT_MAPPING_ATTEMPTS", default = 2)]
    pub attempts: i64,
    /// `ai_import_mapping.timeout_seconds`: how long each try waits for Jev.
    // @parity config:ai_import_mapping.timeout_seconds
    #[env("AI_IMPORT_MAPPING_TIMEOUT_SECONDS", default = 5)]
    pub timeout_seconds: i64,
    /// `ai_import_mapping.report_every_minutes`: the window one kind of failure is reported once in.
    // @parity config:ai_import_mapping.report_every_minutes
    #[env("AI_IMPORT_MAPPING_REPORT_EVERY_MINUTES", default = 15)]
    pub report_every_minutes: i64,
    /// `ai_import_mapping.cache_ttl_days`: how long a suggestion is kept for the same layout.
    // @parity config:ai_import_mapping.cache_ttl_days
    #[env("AI_IMPORT_MAPPING_CACHE_TTL_DAYS", default = 30)]
    pub cache_ttl_days: i64,
}

impl AiImportMapping {
    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            enabled: parity::config("ai_import_mapping.enabled", || env.enabled).await?,
            free_users_enabled: parity::config("ai_import_mapping.free_users_enabled", || env.free_users_enabled)
                .await?,
            min_confidence: parity::config("ai_import_mapping.min_confidence", || env.min_confidence).await?,
            attempts: parity::config("ai_import_mapping.attempts", || env.attempts).await?,
            timeout_seconds: parity::config("ai_import_mapping.timeout_seconds", || env.timeout_seconds).await?,
            report_every_minutes: parity::config("ai_import_mapping.report_every_minutes", || env.report_every_minutes)
                .await?,
            cache_ttl_days: parity::config("ai_import_mapping.cache_ttl_days", || env.cache_ttl_days).await?,
        })
    }
}
