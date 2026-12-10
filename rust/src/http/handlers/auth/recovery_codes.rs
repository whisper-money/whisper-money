//! The recovery codes, listed and regenerated from the settings page: Fortify's
//! `RecoveryCodeController`.

use laravel::prelude::*;

use super::done;
use crate::actions::two_factor;
use crate::models::User;

/// The codes, decrypted; an empty list unless the user has both a secret and codes.
// @parity route:GET /user/two-factor-recovery-codes
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Vec<String>>> {
    if user.two_factor_secret.is_none() {
        return Ok(Json(Vec::new()));
    }

    Ok(Json(two_factor::recovery_codes(&user)?))
}

// @parity route:POST /user/two-factor-recovery-codes
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    two_factor::generate_new_recovery_codes(&mut user).await?;

    Ok(done(&request, "recovery-codes-generated"))
}
