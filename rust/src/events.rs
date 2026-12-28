//! The events the app dispatches.

use laravel::event::Event;
use laravel::queue::Queueable;
use serde::Serialize;
use serde_json::Value;

use crate::models::{Transaction, User};
use crate::parity::PortOf;

/// A user signed up. [`crate::listeners::send_email_verification_notification`],
/// [`crate::listeners::seed_default_categories`] and [`crate::listeners::schedule_drip_emails`]
/// listen to it.
#[derive(Clone, Debug, Event, Serialize)]
pub struct Registered {
    pub user: User,
}

impl PortOf for Registered {
    const STORED_CLASS: &'static str = "Illuminate\\Auth\\Events\\Registered";
}

/// A user verified their email address, which [`crate::listeners::sync_user_to_resend`] listens to.
#[derive(Clone, Debug, Event, Queueable, Serialize)]
pub struct Verified {
    pub user: User,
}

impl PortOf for Verified {
    const STORED_CLASS: &'static str = "Illuminate\\Auth\\Events\\Verified";
}

/// A user reset their forgotten password.
#[derive(Clone, Debug, Event, Serialize)]
pub struct PasswordReset {
    pub user: User,
}

impl PortOf for PasswordReset {
    const STORED_CLASS: &'static str = "Illuminate\\Auth\\Events\\PasswordReset";
}

/// Declares the events of two-factor authentication that carry only the user, each with the class
/// name `test_hooks::captured` records it under.
macro_rules! two_factor_events {
    ($($(#[$doc:meta])* $name:ident => $stored_class:literal;)+) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, Event, Serialize)]
        pub struct $name {
            pub user: User,
        }

        impl PortOf for $name {
            const STORED_CLASS: &'static str = $stored_class;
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
    const STORED_CLASS: &'static str = "Laravel\\Fortify\\Events\\RecoveryCodeReplaced";
}

/// Stripe sent a webhook whose signature holds, dispatched before anything is done about it,
/// whatever its type.
#[derive(Clone, Debug, Event, Queueable, Serialize)]
pub struct WebhookReceived {
    pub payload: Value,
}

impl PortOf for WebhookReceived {
    const STORED_CLASS: &'static str = "Laravel\\Cashier\\Events\\WebhookReceived";
}

/// A webhook was acted on. The local subscription is already in step with the payload.
#[derive(Clone, Debug, Event, Serialize)]
pub struct WebhookHandled {
    pub payload: Value,
}

impl PortOf for WebhookHandled {
    const STORED_CLASS: &'static str = "Laravel\\Cashier\\Events\\WebhookHandled";
}

/// A transaction was created. There is no model hook after a write, so whoever creates one
/// dispatches it.
#[derive(Clone, Debug, Event, Queueable, Serialize)]
pub struct TransactionCreated {
    pub transaction: Transaction,
}

impl PortOf for TransactionCreated {
    const STORED_CLASS: &'static str = "App\\Events\\TransactionCreated";
}

/// A transaction was saved with changes, dispatched by whoever updates one. `changed` names the
/// columns the save wrote.
#[derive(Clone, Debug, Event, Queueable, Serialize)]
pub struct TransactionUpdated {
    pub transaction: Transaction,
    /// The columns the save wrote. Owned strings so the event can travel through the queue to the
    /// budget listeners.
    #[serde(default)]
    pub changed: Vec<String>,
}

impl TransactionUpdated {
    #[must_use]
    pub fn was_changed(&self, columns: &[&str]) -> bool {
        self.changed.iter().any(|column| columns.contains(&column.as_str()))
    }
}

impl PortOf for TransactionUpdated {
    const STORED_CLASS: &'static str = "App\\Events\\TransactionUpdated";
}

/// A transaction was (soft) deleted, dispatched by whoever deletes one.
#[derive(Clone, Debug, Event, Queueable, Serialize)]
pub struct TransactionDeleted {
    pub transaction: Transaction,
}

impl PortOf for TransactionDeleted {
    const STORED_CLASS: &'static str = "App\\Events\\TransactionDeleted";
}
