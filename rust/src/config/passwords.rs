use crate::config::env_values::EnvValues;
use crate::parity;

/// `auth.password_timeout`, the only one of [`Passwords`] read from the environment.
#[derive(Clone, Debug)]
pub struct PasswordTimeout {
    pub seconds: i64,
}

impl PasswordTimeout {
    /// `AUTH_PASSWORD_TIMEOUT`, in seconds: three hours unless set.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            seconds: env.value("AUTH_PASSWORD_TIMEOUT", "10800").to_int(),
        }
    }
}

/// How long password confirmations and the reset and verification links last.
#[derive(Clone, Debug)]
pub struct Passwords {
    /// `auth.password_timeout`: seconds a password confirmation lasts.
    pub confirmation_timeout: i64,
    /// `auth.passwords.users.expire`: minutes a reset link works.
    pub reset_expiry_minutes: i64,
    /// `auth.passwords.users.throttle`: seconds before a user can ask for another reset link.
    pub reset_throttle_seconds: i64,
    /// `auth.verification.expire`: minutes a verification link works.
    pub verification_expiry_minutes: i64,
}

impl Passwords {
    /// The settings as the request sees them: with a test's overrides, when the test hooks
    /// are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let timeout = laravel::config().section::<PasswordTimeout>().seconds;

        Ok(Self {
            confirmation_timeout: parity::config("auth.password_timeout", || timeout).await?,
            reset_expiry_minutes: parity::config("auth.passwords.users.expire", || 60).await?,
            reset_throttle_seconds: parity::config("auth.passwords.users.throttle", || 60).await?,
            verification_expiry_minutes: parity::config("auth.verification.expire", || 60).await?,
        })
    }
}
