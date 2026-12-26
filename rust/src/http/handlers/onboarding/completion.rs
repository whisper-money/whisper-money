//! `OnboardingController::complete`: the end of the flow.

use laravel::model::update;
use laravel::prelude::*;

use crate::http::auth_entry_point::HOME;
use crate::models::User;

/// Marks the user onboarded and sends them to the dashboard. Nothing is queued here: the AI batch
/// already left with the suggestions step.
// @parity route:POST /onboarding/complete
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    update!(user {
        onboarded_at: Some(laravel::now().timestamp())
    })
    .await?;

    Ok(Redirect::to(laravel::url::to(HOME)))
}
