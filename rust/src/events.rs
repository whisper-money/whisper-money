//! The events the PHP app's code listens for, ported with the PHP class each one stands for.

use laravel::event::Event;
use serde::Serialize;

use crate::models::User;
use crate::parity::PortOf;

/// A user signed in through the session guard: `Illuminate\Auth\Events\Login`.
#[derive(Clone, Debug, Event, Serialize)]
pub struct Login {
    pub guard: String,
    pub user: User,
    pub remember: bool,
}

impl PortOf for Login {
    const PHP_CLASS: &'static str = "Illuminate\\Auth\\Events\\Login";
}

/// A user signed up: `Illuminate\Auth\Events\Registered`.
///
/// TODO: two of the PHP app's listeners are not ported yet: the `FortifyServiceProvider` closure
/// that runs `CreateDefaultCategories` (a 600-line action of its own) and
/// `ScheduleDripEmailsListener` (with the drip email jobs). Laravel's
/// `SendEmailVerificationNotification` is [`crate::listeners::send_email_verification_notification`].
#[derive(Clone, Debug, Event, Serialize)]
pub struct Registered {
    pub user: User,
}

impl PortOf for Registered {
    const PHP_CLASS: &'static str = "Illuminate\\Auth\\Events\\Registered";
}

/// A user verified their email address: `Illuminate\Auth\Events\Verified`.
///
/// TODO: the PHP app's `SyncUserToResendListener` (adds the user to the Resend audience) isn't
/// ported yet: it needs `ResendService`.
#[derive(Clone, Debug, Event, Serialize)]
pub struct Verified {
    pub user: User,
}

impl PortOf for Verified {
    const PHP_CLASS: &'static str = "Illuminate\\Auth\\Events\\Verified";
}

/// A user reset their forgotten password: `Illuminate\Auth\Events\PasswordReset`.
#[derive(Clone, Debug, Event, Serialize)]
pub struct PasswordReset {
    pub user: User,
}

impl PortOf for PasswordReset {
    const PHP_CLASS: &'static str = "Illuminate\\Auth\\Events\\PasswordReset";
}

/// Declares the events of Fortify's two-factor authentication that carry only the user, each with
/// the PHP class it ports.
macro_rules! two_factor_events {
    ($($(#[$doc:meta])* $name:ident => $php_class:literal;)+) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, Event, Serialize)]
        pub struct $name {
            pub user: User,
        }

        impl PortOf for $name {
            const PHP_CLASS: &'static str = $php_class;
        }
    )+};
}

two_factor_events! {
    /// A user with two-factor on gave the right password and was sent to the challenge.
    TwoFactorAuthenticationChallenged => "Laravel\\Fortify\\Events\\TwoFactorAuthenticationChallenged";
    /// A user turned two-factor on: a secret and recovery codes were stored, yet to be confirmed.
    TwoFactorAuthenticationEnabled => "Laravel\\Fortify\\Events\\TwoFactorAuthenticationEnabled";
    /// A user confirmed two-factor with a code from their authenticator app.
    TwoFactorAuthenticationConfirmed => "Laravel\\Fortify\\Events\\TwoFactorAuthenticationConfirmed";
    /// A user turned two-factor off.
    TwoFactorAuthenticationDisabled => "Laravel\\Fortify\\Events\\TwoFactorAuthenticationDisabled";
    /// A user's eight recovery codes were replaced by new ones.
    RecoveryCodesGenerated => "Laravel\\Fortify\\Events\\RecoveryCodesGenerated";
    /// The challenge took a code or a recovery code.
    ValidTwoFactorAuthenticationCodeProvided => "Laravel\\Fortify\\Events\\ValidTwoFactorAuthenticationCodeProvided";
    /// The challenge refused a code or a recovery code.
    TwoFactorAuthenticationFailed => "Laravel\\Fortify\\Events\\TwoFactorAuthenticationFailed";
}

/// A recovery code was used up at the challenge and replaced by a new one.
#[derive(Clone, Debug, Event, Serialize)]
pub struct RecoveryCodeReplaced {
    pub user: User,
    pub code: String,
}

impl PortOf for RecoveryCodeReplaced {
    const PHP_CLASS: &'static str = "Laravel\\Fortify\\Events\\RecoveryCodeReplaced";
}
