//! "Hide" on the dashboard's "Finish setting up" card: for good, and on every device.

use laravel::prelude::*;

use crate::models::User;
use crate::services::dashboards;

// @parity route:POST /dashboard/setup/dismiss
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<StatusCode> {
    dashboards::setup::dismiss_setup_checklist(&mut user).await?;

    Ok(StatusCode::NO_CONTENT)
}
