//! The two-factor settings page: the PHP app's `Settings\TwoFactorAuthenticationController` with
//! its `TwoFactorAuthenticationRequest`, behind `auth` and `password.confirm`.

use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::session::Session;

use crate::actions::two_factor;
use crate::models::User;
use crate::parity;

/// The session key holding when the page last saw the user without two-factor on.
const EMPTY_AT: &str = "two_factor_empty_at";

/// The session key holding when the page first showed a secret yet to confirm. Enabling a new
/// secret forgets it.
pub const CONFIRMING_AT: &str = "two_factor_confirming_at";

/// The `fortify.features` entry of two-factor authentication.
const TWO_FACTOR_FEATURE: &str = "two-factor-authentication";

// @parity route:GET /settings/two-factor
// @parity inertia:settings/two-factor
// @parity form-request:App\Http\Requests\Settings\TwoFactorAuthenticationRequest
pub async fn show(Authenticated(mut user): Authenticated<User>, session: Session) -> laravel::Result<Response> {
    let features: Vec<String> = parity::config("fortify.features", || vec![TWO_FACTOR_FEATURE.to_owned()]).await?;
    if !features.iter().any(|feature| feature == TWO_FACTOR_FEATURE) {
        return Err(laravel::abort(403));
    }

    ensure_state_is_valid(&mut user, &session).await?;

    Ok(inertia::render(
        "settings/two-factor",
        props! {
            "twoFactorEnabled" => user.has_enabled_two_factor_authentication(),
            "requiresConfirmation" => true,
        },
    )
    .into_response())
}

/// Turns off a secret the user never confirmed once they leave the page and come back, as Fortify's
/// `InteractsWithTwoFactorState::ensureStateIsValid()` does: the first visit after enabling stamps
/// `two_factor_confirming_at`, and any later one without a failed code to retry (old `code` input)
/// disables it.
async fn ensure_state_is_valid(user: &mut User, session: &Session) -> laravel::Result<()> {
    let now = laravel::now().timestamp().as_second();

    if !user.has_enabled_two_factor_authentication() {
        session.put(EMPTY_AT, now);
    }

    let has_just_begun_confirming = user.two_factor_secret.is_some()
        && user.two_factor_confirmed_at.is_none()
        && session.has(EMPTY_AT)
        && !session.has(CONFIRMING_AT);
    if has_just_begun_confirming {
        session.put(CONFIRMING_AT, now);
    }

    let has_code_to_retry = session
        .old::<serde_json::Value>("code")
        .is_some_and(|code| !code.is_null());
    let never_finished_confirming = !has_code_to_retry
        && user.two_factor_confirmed_at.is_none()
        && session.get::<i64>(CONFIRMING_AT).unwrap_or(0) != now;
    if never_finished_confirming {
        two_factor::disable(user).await?;
        session.put(EMPTY_AT, now);
        session.forget(CONFIRMING_AT);
    }

    Ok(())
}
