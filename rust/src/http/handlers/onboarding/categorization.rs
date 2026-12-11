//! `OnboardingController::categorize`: the AI pass over whatever the suggestions step left
//! uncategorized, asked for when the user leaves that step by any of its exits.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::User;

/// Answers whether the batch was queued.
///
/// Partial: `CategorizeOnboardingTransactionsJob`, the AI categorizer it runs and the
/// `AiCategorizationGate` that decides it aren't ported, so nothing is queued and the answer is
/// PHP's for a user the gate turns away (the onboarding ignores it either way). TODO(D5): queue the
/// job on the `ai` queue for a user the gate lets through, and answer `true` then.
// @parity route:POST /onboarding/categorize partial
pub async fn store(Authenticated(_user): Authenticated<User>) -> Json<Value> {
    Json(json!({ "queued": false }))
}
