use crate::config::env_values::EnvValues;

use crate::parity;

/// `config/full_import.php`: the master switch of the full import from another app.
#[derive(Clone, Debug)]
pub struct FullImport {
    /// `full_import.enabled`: off, no one may start an import; past ones stay in Settings.
    // @parity config:full_import.enabled
    pub enabled: bool,
}

impl FullImport {
    /// `config/full_import.php`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            enabled: env.value("FULL_IMPORT_ENABLED", true).to_bool(),
        }
    }

    /// Whether the switch is on, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn enabled() -> laravel::Result<bool> {
        let env = laravel::config().section::<Self>().clone();

        parity::config("full_import.enabled", || env.enabled).await
    }
}
