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
/// TODO: the PHP app's listeners are not ported yet. Laravel's `SendEmailVerificationNotification`
/// (`VerifyEmailNotification`, with the email verification follow-up of A11), the
/// `FortifyServiceProvider` closure that runs `CreateDefaultCategories` (with the categories model)
/// and `ScheduleDripEmailsListener` (with the drip email jobs).
#[derive(Clone, Debug, Event, Serialize)]
pub struct Registered {
    pub user: User,
}

impl PortOf for Registered {
    const PHP_CLASS: &'static str = "Illuminate\\Auth\\Events\\Registered";
}
