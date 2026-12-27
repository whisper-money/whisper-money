//! `OnboardingController::reveal`: the numbers the reveal step is written about.

use laravel::prelude::*;
use serde_json::Value;

use crate::models::User;
use crate::services::onboarding_reveal;

/// Its own request rather than a page prop: it reads a year of movements, which every other step
/// would pay for on each render without showing it.
// @parity route:GET /onboarding/reveal
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(onboarding_reveal::reveal(&user).await?))
}
