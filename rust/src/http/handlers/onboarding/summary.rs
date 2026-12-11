//! `OnboardingController::summary`: what the user has to show for the flow, for the two screens
//! that close it.

use laravel::prelude::*;
use serde_json::Value;

use crate::models::User;
use crate::services::onboarding_summary;

/// Its own request for the same reason the reveal is: it reads a year of movements.
// @parity route:GET /onboarding/summary
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(onboarding_summary::summary(&user).await?))
}
