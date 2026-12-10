//! Listeners of the events in [`crate::events`] that ports a PHP listener.

use laravel::event::{Event, listener};
use laravel::model::update;

use crate::actions::default_categories::create_default_categories;
use crate::events::{Login, Registered};
use crate::http::middleware::current_language;
use crate::notifications::VerifyEmailNotification;

/// Records when the user last signed in, without firing model events:
/// `App\Listeners\UpdateLastLoggedInAt`.
// @parity listener:App\Listeners\UpdateLastLoggedInAt@handle
#[listener]
pub async fn update_last_logged_in_at(event: Event<Login>) -> laravel::Result<()> {
    let mut user = event.user.clone();

    update!(user {
        last_logged_in_at: Some(laravel::now().timestamp())
    })
    .quietly()
    .await?;

    Ok(())
}

/// Emails a new user the link that verifies their address, unless they start out verified, as
/// they do while email verification is off: Laravel's `SendEmailVerificationNotification`, which
/// the framework registers for `Registered`.
#[listener]
pub async fn send_email_verification_notification(event: Event<Registered>) -> laravel::Result<()> {
    if event.user.email_verified_at.is_some() {
        return Ok(());
    }

    VerifyEmailNotification::send_to(&event.user).await
}

/// Gives a new user the default categories of their language: the `FortifyServiceProvider`
/// closure that runs `CreateDefaultCategories`.
// @parity listener:closure:Illuminate\Auth\Events\Registered@app/Providers/FortifyServiceProvider.php
#[listener]
pub async fn seed_default_categories(event: Event<Registered>) -> laravel::Result<()> {
    let mut user = event.user.clone();

    create_default_categories(&mut user, &current_language()).await
}
