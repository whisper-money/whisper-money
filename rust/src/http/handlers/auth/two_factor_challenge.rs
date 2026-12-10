//! The second step of signing in with two-factor on: Fortify's
//! `TwoFactorAuthenticatedSessionController`, `TwoFactorLoginRequest` and the PHP app's
//! `TwoFactorLoginResponse`. The login put the user in the session as `login.id` (see
//! [`super::session::store`]); a code or an unused recovery code signs them in.

use laravel::auth::Auth;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::{InvalidInput, ValidRequest};

use crate::actions::two_factor;
use crate::events::{TwoFactorAuthenticationFailed, ValidTwoFactorAuthenticationCodeProvided};
use crate::http::auth_entry_point::{LOGIN_ID, LOGIN_REMEMBER, redirect_to_intended, returning_user_cookie};
use crate::models::User;
use crate::models::concerns::SoftDeletes;

const CHALLENGE: &str = "/two-factor-challenge";

#[laravel::input]
#[validate(anyone)]
pub struct Challenge {
    code: Option<String>,
    recovery_code: Option<String>,
}

/// The challenge page, for a visitor who got past the password: anyone else goes to the login form.
// @parity route:GET /two-factor-challenge
// @parity inertia:auth/two-factor-challenge
pub async fn create(session: Session) -> laravel::Result<Response> {
    if challenged_user(&session).await?.is_none() {
        return Ok(Redirect::to(laravel::url::to("/login")).into_response());
    }

    Ok(inertia::render("auth/two-factor-challenge", props! {}).into_response())
}

/// Signs the challenged user in when they give the current code, or one of their recovery codes,
/// which is then replaced. Either one ends the challenge (`login.id` is forgotten), a wrong one
/// keeps it open.
// @parity route:POST /two-factor-challenge
pub async fn store(auth: Auth<User>, session: Session, input: ValidRequest<Challenge>) -> laravel::Result<Response> {
    let (challenge, request) = input.into_parts();
    let Some(mut user) = challenged_user(&session).await? else {
        return failed(&challenge, &request);
    };

    if let Some(code) = two_factor::valid_recovery_code(&user, challenge.recovery_code.as_deref())? {
        two_factor::replace_recovery_code(&mut user, &code).await?;
    } else if !two_factor::verify_code(&user, challenge.code.as_deref()).await? {
        TwoFactorAuthenticationFailed { user }.dispatch().await?;

        return failed(&challenge, &request);
    }
    session.forget(LOGIN_ID);

    ValidTwoFactorAuthenticationCodeProvided { user: user.clone() }
        .dispatch()
        .await?;

    let remember = session.pull::<bool>(LOGIN_REMEMBER).unwrap_or(false);
    super::log_in(&auth, user, remember).await?;

    let response = if request.wants_json() {
        StatusCode::NO_CONTENT.into_response()
    } else {
        redirect_to_intended(&session)?
    };

    Ok(response.with_cookie(returning_user_cookie()))
}

/// The user the login left in the session, unless they've been deleted since.
async fn challenged_user(session: &Session) -> laravel::Result<Option<User>> {
    let Some(id) = session.get::<laravel::str::Uuid>(LOGIN_ID) else {
        return Ok(None);
    };

    Ok(User::find(id).await?.filter(|user| !user.is_deleted()))
}

/// Fortify's `FailedTwoFactorLoginResponse`: the error goes on the recovery code field when one
/// was given (`filled()`, so a blank one doesn't count), else on the code. A `422` for JSON, else back to the challenge.
fn failed(challenge: &Challenge, request: &Request) -> laravel::Result<Response> {
    let errors = if challenge
        .recovery_code
        .as_deref()
        .is_some_and(|code| !code.trim().is_empty())
    {
        InvalidInput::new().with("recovery_code", "The provided two factor recovery code was invalid.")
    } else {
        InvalidInput::new().with("code", "The provided two factor authentication code was invalid.")
    };

    if request.wants_json() {
        return Err(errors.into());
    }

    Ok(Redirect::to(laravel::url::to(CHALLENGE))
        .with_errors(errors)
        .into_response())
}
