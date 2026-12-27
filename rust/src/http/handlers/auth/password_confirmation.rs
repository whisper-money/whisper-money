//! Confirming the password before a sensitive page: Fortify's `ConfirmablePasswordController` and
//! `ConfirmedPasswordStatusController`, which the `password.confirm` middleware
//! ([`crate::http::middleware::require_password`]) sends the user through.

use laravel::hash;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::{ValidRequest, invalid};
use serde_json::json;

use crate::config::passwords::Passwords;
use crate::http::auth_entry_point::{HOME, redirect_to_intended_or};
use crate::http::middleware::{CONFIRMED_AT, current_language, seconds_since_confirmed};
use crate::locale::Translations;
use crate::models::User;
use crate::support::timebox;

#[laravel::input]
#[validate(anyone)]
pub struct Confirmation {
    password: Option<String>,
}

#[laravel::query]
pub struct StatusQuery {
    seconds: Option<String>,
}

// @parity route:GET /user/confirm-password
// @parity inertia:auth/confirm-password
pub async fn create() -> Page {
    inertia::render("auth/confirm-password", props! {})
}

/// Records the confirmation and goes on to the page that asked for it, when the password is the
/// user's.
// @parity route:POST /user/confirm-password
pub async fn store(
    user: Authenticated<User>,
    session: Session,
    input: ValidRequest<Confirmation>,
) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let check = async {
        Ok(match &form.password {
            Some(password) => hash::check(password, &user.password).await,
            None => false,
        })
    };
    let confirmed = timebox::call(check, |confirmed| *confirmed).await?;

    if !confirmed {
        let message = Translations::of(&current_language()).get("The provided password was incorrect.");
        invalid!(password => message);
    }

    session.put(CONFIRMED_AT, laravel::now().timestamp().as_second());

    if request.wants_json() {
        return Ok((StatusCode::CREATED, Json("")).into_response());
    }

    redirect_to_intended_or(&session, HOME)
}

/// Whether the password was confirmed within `seconds` (the password timeout by default), and if
/// so how long ago, in `X-Retry-After`.
// @parity route:GET /user/confirmed-password-status
pub async fn show(session: Session, Query(query): Query<StatusQuery>) -> laravel::Result<Response> {
    let timeout = match query.seconds.and_then(|seconds| seconds.parse().ok()) {
        Some(seconds) => seconds,
        None => Passwords::current().await?.confirmation_timeout,
    };
    let since = seconds_since_confirmed(&session);
    // `<`, where the middleware lets `<=` through: both as in PHP...
    let confirmed = since < timeout;
    let response = Json(json!({ "confirmed": confirmed })).into_response();

    if confirmed && since != 0 {
        return Ok(response.with_header("X-Retry-After", since.to_string()));
    }

    Ok(response)
}
