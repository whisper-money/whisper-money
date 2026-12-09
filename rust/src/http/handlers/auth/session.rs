//! Signing in and out: Fortify's `AuthenticatedSessionController`, with the PHP app's
//! `authenticateUsing` callback and `LoginResponse`.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::{ValidRequest, invalid};
use serde_json::json;

use crate::config::accounts::Accounts;
use crate::config::registration::Registration;
use crate::events::Login;
use crate::http::auth_entry_point::{redirect_to_intended, returning_user_cookie};
use crate::http::middleware::current_language;
use crate::locale;
use crate::models::User;

/// Where Fortify sends a login that still needs the second factor: `two-factor.login`.
const TWO_FACTOR_CHALLENGE: &str = "/two-factor-challenge";

/// Fortify's `LoginRequest`. Fortify lowercases the email before it looks the user up.
#[laravel::input]
#[validate(anyone)]
pub struct Credentials {
    #[transform(lowercase)]
    #[validate(required)]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

// @parity route:GET /login
// @parity inertia:auth/login
pub async fn create(session: Session) -> laravel::Result<Page> {
    Ok(inertia::render(
        "auth/login",
        props! {
            "canResetPassword" => true,
            "canRegister" => Registration::current().await?.enabled,
            "status" => session.get::<String>("status"),
        },
    ))
}

/// Signs the user in, or, when they confirmed two-factor authentication, keeps who they are in
/// the session (`login.id`, `login.remember`) and sends them to the challenge, as Fortify's
/// `RedirectIfTwoFactorAuthenticatable` does.
///
/// Partial: Fortify's `Failed` and `TwoFactorAuthenticationChallenged` events aren't dispatched
/// (nothing in the PHP app listens for them), and a failure isn't held to Fortify's 200 ms timebox;
/// `Auth::validate` hashes even when no user matches, so a miss costs about the same as a wrong
/// password.
// @parity route:POST /login partial
pub async fn store(auth: Auth<User>, session: Session, input: ValidRequest<Credentials>) -> laravel::Result<Response> {
    let (credentials, request) = input.into_parts();
    let Some(user) = authenticate(&auth, &credentials).await? else {
        invalid!(email => locale::failed_login_message(&current_language()));
    };

    if user.two_factor_secret.is_some() && user.two_factor_confirmed_at.is_some() {
        session.put("login.id", user.id);
        session.put("login.remember", credentials.remember);

        if request.wants_json() {
            return Ok(Json(json!({ "two_factor": true })).into_response());
        }

        return Ok(Redirect::to(laravel::url::to(TWO_FACTOR_CHALLENGE)).into_response());
    }

    auth.login(&user).remember(credentials.remember).await?;
    Login {
        guard: "web".to_owned(),
        user,
        remember: credentials.remember,
    }
    .dispatch()
    .await?;

    let response = if request.wants_json() {
        Json(json!({ "two_factor": false })).into_response()
    } else {
        redirect_to_intended(&session)?
    };

    Ok(response.with_cookie(returning_user_cookie()))
}

/// Signs the user out: the session is invalidated, its CSRF token regenerated and the user's
/// remember token cycled.
// @parity route:POST /logout
pub async fn destroy(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    auth.logout().await?;

    if request.wants_json() {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    Ok(Redirect::to(laravel::url::to("/")).into_response())
}

/// The PHP app's `Fortify::authenticateUsing`: the user with that email and password, unless they
/// are deleted, or are the demo account while the demo is off.
async fn authenticate(auth: &Auth<User>, credentials: &Credentials) -> laravel::Result<Option<User>> {
    let accounts = Accounts::current().await?;
    let user = auth.validate(&credentials.email, &credentials.password).await?;

    Ok(user.filter(|user| !user.is_deleted() && (accounts.demo_enabled || !user.is_demo_account(&accounts))))
}
