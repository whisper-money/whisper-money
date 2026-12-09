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
