//! Turning two-factor on and off from the settings page: Fortify's
//! `TwoFactorAuthenticationController`, behind `auth` and `password.confirm`.

use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::ValidRequest;

use super::done;
use crate::actions::two_factor;
use crate::http::handlers::settings::two_factor::CONFIRMING_AT;
use crate::models::User;

#[laravel::input]
#[validate(anyone)]
pub struct Enable {
    #[serde(default)]
    force: bool,
}

/// Gives the user a secret and recovery codes to confirm, keeping the ones they have unless
/// `force` is set.
// @parity route:POST /user/two-factor-authentication
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    input: ValidRequest<Enable>,
) -> laravel::Result<Response> {
    let (enable, request) = input.into_parts();
    two_factor::enable(&mut user, enable.force).await?;

    if user.two_factor_secret.is_some() && user.two_factor_confirmed_at.is_none() {
        session.forget(CONFIRMING_AT);
    }

    Ok(done(&request, "two-factor-authentication-enabled"))
}

// @parity route:DELETE /user/two-factor-authentication
pub async fn destroy(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    two_factor::disable(&mut user).await?;

    Ok(done(&request, "two-factor-authentication-disabled"))
}
