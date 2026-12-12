//! `AiConsentController`: the broad "use AI to help understand my finances" consent.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::actions::categorization_backfill;
use crate::models::User;

/// Records the consent, puts the prompt away and starts the backfill of what is uncategorized,
/// answering with the backfill to poll (`null` when none started).
// @parity route:POST /ai/consent
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    user.record_ai_consent().await?;
    user.dismiss_ai_consent_prompt().await?;

    Ok(Json(json!({
        "consented": true,
        "categorization": categorization_backfill::start(&user).await?,
    })))
}

/// Puts the prompt away for good without consenting.
// @parity route:POST /ai/consent/dismiss
pub async fn dismiss(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    user.dismiss_ai_consent_prompt().await?;

    Ok(Json(json!({ "dismissed": true })))
}

/// Revokes the consent.
// @parity route:DELETE /ai/consent
pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    user.revoke_ai_consent().await?;

    Ok(Json(json!({ "consented": false })))
}
