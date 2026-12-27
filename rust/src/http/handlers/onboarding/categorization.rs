//! `OnboardingController::categorize`: the AI pass over whatever the suggestions step left
//! uncategorized, asked for when the user leaves that step by any of its exits.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::jobs::ai::CategorizeOnboardingTransactionsJob;
use crate::models::User;
use crate::services::ai::gate;

/// Queues the batch for a user the gate lets through, answering whether it did.
// @parity route:POST /onboarding/categorize
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let queued = gate::categorization_allows(&user).await?;
    if queued {
        CategorizeOnboardingTransactionsJob::dispatch_for(user).await?;
    }

    Ok(Json(json!({ "queued": queued })))
}
