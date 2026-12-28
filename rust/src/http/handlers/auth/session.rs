//! Signing in and out: Fortify's `AuthenticatedSessionController`, with the PHP app's
//! `authenticateUsing` callback and `LoginResponse`.

use laravel::auth::Auth;
use laravel::hash::{self, Password};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::{ValidRequest, invalid};
use serde_json::json;

use crate::config::accounts::Accounts;
use crate::config::registration::Registration;
use crate::events::TwoFactorAuthenticationChallenged;
use crate::http::auth_entry_point::{LOGIN_ID, LOGIN_REMEMBER, redirect_to_intended, returning_user_cookie};
use crate::http::middleware::current_language;
use crate::locale;
use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::services::oauth::transient_token;
use crate::support::timebox;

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
/// Fortify's `Failed` event isn't dispatched, as nothing in the PHP app listens for it.
// @parity route:POST /login
pub async fn store(auth: Auth<User>, session: Session, input: ValidRequest<Credentials>) -> laravel::Result<Response> {
    let (credentials, request) = input.into_parts();
    let Some(user) = timebox::call(authenticate(&credentials), Option::is_some).await? else {
        invalid!(email => locale::language_line(&current_language(), "auth.failed"));
    };

    if user.has_enabled_two_factor_authentication() {
        session.put(LOGIN_ID, user.id);
        session.put(LOGIN_REMEMBER, credentials.remember);
        TwoFactorAuthenticationChallenged { user }.dispatch().await?;

        if request.wants_json() {
            return Ok(Json(json!({ "two_factor": true })).into_response());
        }

        return Ok(Redirect::to(laravel::url::to("/two-factor-challenge")).into_response());
    }

    auth.login(&user).remember(credentials.remember).await?;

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

    let response = if request.wants_json() {
        StatusCode::NO_CONTENT.into_response()
    } else {
        Redirect::to(laravel::url::to("/")).into_response()
    };

    Ok(transient_token::forget(&request, response))
}

/// The PHP app's `Fortify::authenticateUsing`: the user with that email and password, unless they
/// are deleted, or are the demo account while the demo is off.
async fn authenticate(credentials: &Credentials) -> laravel::Result<Option<User>> {
    let accounts = Accounts::current().await?;
    let user = User::query()
        .filter(User::email.eq(&credentials.email) & User::not_deleted())
        .first()
        .await?;
    let Some(user) = user else {
        return Ok(None);
    };
    if !hash::check(&credentials.password, &user.password).await {
        return Ok(None);
    }

    Ok(Some(user).filter(|user| accounts.demo_enabled || !user.is_demo_account(&accounts)))
}
