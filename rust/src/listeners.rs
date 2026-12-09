//! Listeners of the events in [`crate::events`] that ports a PHP listener.

use laravel::event::{Event, listener};
use laravel::model::update;

use crate::events::Login;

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
