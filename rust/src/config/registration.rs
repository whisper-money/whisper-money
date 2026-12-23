use laravel::config::Section;

use crate::config::php_env::PhpEnv;
use crate::parity;

/// How sign-ups work: `auth.registration_enabled` and `mail.email_verification_enabled`, from the
/// PHP app's variables and with its defaults.
#[derive(Clone, Debug, Section)]
pub struct Registration {
    /// `auth.registration_enabled`: off, the sign-up form and its endpoint answer `403`.
    // @parity config:auth.registration_enabled
    pub enabled: bool,
    /// `mail.email_verification_enabled`: off, a new user starts out verified.
    // @parity config:mail.email_verification_enabled
    pub verifies_email: bool,
}

impl Registration {
    /// `auth.registration_enabled` and `mail.email_verification_enabled`, read for their truth.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        Self {
            enabled: env.value("REGISTRATION_ENABLED", true).to_bool(),
            verifies_email: env.value("EMAIL_VERIFICATION_ENABLED", true).to_bool(),
        }
    }

    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            enabled: parity::config("auth.registration_enabled", || env.enabled).await?,
            verifies_email: parity::config("mail.email_verification_enabled", || env.verifies_email).await?,
        })
    }
}
