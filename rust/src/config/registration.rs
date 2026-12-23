use laravel::config::Section;

use crate::parity;

/// How sign-ups work: `auth.registration_enabled` and `mail.email_verification_enabled`, from the
/// PHP app's variables and with its defaults.
#[derive(Clone, Debug, Section)]
pub struct Registration {
    /// `auth.registration_enabled`: off, the sign-up form and its endpoint answer `403`.
    // @parity config:auth.registration_enabled
    #[env("REGISTRATION_ENABLED", default = true)]
    pub enabled: bool,
    /// `mail.email_verification_enabled`: off, a new user starts out verified.
    // @parity config:mail.email_verification_enabled
    #[env("EMAIL_VERIFICATION_ENABLED", default = true)]
    pub verifies_email: bool,
}

impl Registration {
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
