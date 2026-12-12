use laravel::config::Section;

use crate::parity;

/// `config/ai_import_mapping.php`: when the AI may suggest a file's column mapping (also only with
/// a TypeSafe AI key, [`crate::config::ai::TypeSafe::enabled`]).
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
        })
    }
}
