//! The secret to type into an authenticator app that can't scan the QR code: Fortify's
//! `TwoFactorSecretKeyController`.

use laravel::prelude::*;
use serde_json::json;

use crate::actions::two_factor;
use crate::models::User;

// @parity route:GET /user/two-factor-secret-key
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let Some(secret) = two_factor::secret(&user)? else {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Two factor authentication has not been enabled." })),
        )
            .into_response());
    };

    Ok(Json(json!({ "secretKey": secret })).into_response())
}
