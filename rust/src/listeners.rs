//! Listeners of the events in [`crate::events`] that ports a PHP listener.

use laravel::event::{Event, listener};
use laravel::model::update;

use crate::events::{Login, Registered};
use crate::http::handlers::auth::email_verification::send_verification_link;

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

    send_verification_link(&event.user).await
}
