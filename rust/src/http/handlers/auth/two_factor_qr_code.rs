//! The QR code the settings page shows for the pending secret: Fortify's `TwoFactorQrCodeController`.

use laravel::prelude::*;
use serde_json::json;

use crate::actions::two_factor;
use crate::models::User;

/// The QR code as an inline SVG, and the `otpauth://` URL it encodes; an empty list while the user
/// has no secret.
// @parity route:GET /user/two-factor-qr-code
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<serde_json::Value>> {
    let Some(url) = two_factor::qr_code_url(&user).await? else {
        return Ok(Json(json!([])));
    };

    Ok(Json(json!({ "svg": crate::totp::qr_code_svg(&url)?, "url": url })))
}
