//! "Not interested" on the dashboard's AI Connector notice: for good, and on every device. It doesn't
//! check the flag: switching it off must not strand someone halfway through.

use laravel::prelude::*;

use crate::models::User;
use crate::services::ai_connector;

// @parity route:POST /dashboard/ai-connector/dismiss
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<StatusCode> {
    ai_connector::dismiss(&mut user).await?;

    Ok(StatusCode::NO_CONTENT)
}
