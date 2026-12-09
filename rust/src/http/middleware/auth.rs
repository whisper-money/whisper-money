use laravel::http::middleware::Throttle;
use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;
use serde_json::json;

use crate::http::auth_entry_point::{self, INTENDED};
use crate::http::current_user;

/// Lets only signed-in users through: Laravel's `auth` middleware with the PHP app's
/// `redirectGuestsTo`. A guest gets a `401` when the request expects JSON, else a redirect to the
/// login or sign-up form, which remembers the page of a `GET` to come back to after signing in.
/// A soft-deleted user's session counts as a guest's, as the PHP model's scope leaves them out.
// @parity middleware:alias:auth
#[middleware]
pub async fn authenticate(request: Request, next: Next) -> laravel::Result<Response> {
    if current_user(&request).await?.is_some_and(|user| !user.is_deleted()) {
        return Ok(next.run(request).await);
    }

    if request.expects_json() {
        return Ok((StatusCode::UNAUTHORIZED, Json(json!({ "message": "Unauthenticated." }))).into_response());
    }

    if *request.method() == Method::GET {
        request.session()?.put(INTENDED, request.full_url());
    }

    Ok(Redirect::to(auth_entry_point::guest_redirect(&request).await?).into_response())
}

/// Keeps signed-in users off the pages for guests, sending them to the dashboard: Laravel's
/// `guest` middleware.
// @parity middleware:alias:guest
#[middleware]
pub async fn redirect_if_authenticated(request: Request, next: Next) -> laravel::Result<Response> {
    if current_user(&request).await?.is_some_and(|user| !user.is_deleted()) {
        return Ok(Redirect::to(laravel::url::to(auth_entry_point::HOME)).into_response());
    }

    Ok(next.run(request).await)
}

#[laravel::input]
struct LoginAttempt {
    email: Option<serde_json::Value>,
}

/// Fortify's `login` limiter (`throttle:login`): five attempts a minute for each email address and
/// IP address, signed in or not.
///
/// Partial: PHP also transliterates the address to ASCII (`Str::transliterate`) before keying it,
/// and counts in a fixed one-minute window where `Throttle` refills a token bucket.
// @parity middleware:alias:throttle partial
#[middleware]
pub async fn throttle_login(mut request: Request, next: Next) -> laravel::Result<Response> {
    request.load_input().await?;

    let attempt: LoginAttempt = request.parse().unwrap_or(LoginAttempt { email: None });
    let email = attempt
        .email
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let key = format!("{email}|{}", request.ip());

    Throttle::per_minute(5)
        .bucket("login")
        .by(key)
        .handle(request, next)
        .await
}
