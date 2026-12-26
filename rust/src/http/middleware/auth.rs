use std::sync::LazyLock;

use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::InvalidInput;
use regex::Regex;
use serde_json::json;

use crate::config::accounts::Accounts;
use crate::config::passwords::Passwords;
use crate::config::widgets::Widgets;
use crate::http::auth_entry_point::{self, INTENDED};
use crate::http::current_user;
use crate::http::handlers::translate;
use crate::http::middleware::Throttle;
use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::support::rate_limiter::Hit;

/// Lets only signed-in users through: Laravel's `auth` middleware with the PHP app's
/// `redirectGuestsTo`. A guest gets a `401` when the request expects JSON, else a redirect to the
/// login or sign-up form, which remembers where to come back to after signing in: the page of a
/// `GET`, else the page the request came from (`redirect()->guest()`).
// @parity middleware:alias:auth
#[middleware]
pub async fn authenticate(request: Request, next: Next) -> laravel::Result<Response> {
    if is_signed_in(&request).await? {
        return Ok(next.run(request).await);
    }

    turn_away_guest(&request).await
}

/// What a guest gets where someone has to be signed in: how Laravel answers an
/// `AuthenticationException`.
pub async fn turn_away_guest(request: &Request) -> laravel::Result<Response> {
    if request.expects_json() {
        return Ok((StatusCode::UNAUTHORIZED, Json(json!({ "message": "Unauthenticated." }))).into_response());
    }

    let to = auth_entry_point::guest_redirect(request).await?;

    redirect_guest(request, to)
}

/// Lets only users who verified their email address through, sending the others to the notice
/// that asks them to: Laravel's `verified` middleware (`EnsureEmailIsVerified`). A request that
/// expects JSON gets a `403`.
// @parity middleware:alias:verified
#[middleware]
pub async fn ensure_email_is_verified(request: Request, next: Next) -> laravel::Result<Response> {
    let is_verified = current_user(&request)
        .await?
        .is_some_and(|user| user.email_verified_at.is_some());

    if is_verified {
        return Ok(next.run(request).await);
    }

    if request.expects_json() {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(json!({ "message": "Your email address is not verified." })),
        )
            .into_response());
    }

    redirect_guest(&request, laravel::url::to("/email/verify"))
}

/// Sends a user who hasn't confirmed their password within `auth.password_timeout` seconds to
/// confirm it, then back: Laravel's `password.confirm` middleware (`RequirePassword`). A request
/// that expects JSON gets a `423`.
// @parity middleware:alias:password.confirm
#[middleware]
pub async fn require_password(request: Request, next: Next) -> laravel::Result<Response> {
    let timeout = Passwords::current().await?.confirmation_timeout;

    if seconds_since_confirmed(request.session()?) <= timeout {
        return Ok(next.run(request).await);
    }

    if request.expects_json() {
        return Ok((
            StatusCode::LOCKED,
            Json(json!({ "message": "Password confirmation required." })),
        )
            .into_response());
    }

    redirect_guest(&request, laravel::url::to("/user/confirm-password"))
}

/// The session key holding when the user last confirmed their password, in Unix seconds.
pub const CONFIRMED_AT: &str = "auth.password_confirmed_at";

/// Seconds since the password was last confirmed: since the epoch when it never was.
pub fn seconds_since_confirmed(session: &Session) -> i64 {
    laravel::now().timestamp().as_second() - session.get::<i64>(CONFIRMED_AT).unwrap_or(0)
}

/// Redirects to `to`, remembering where to come back to: the page of a `GET`, else the page the
/// request came from. Laravel's `redirect()->guest()`.
fn redirect_guest(request: &Request, to: String) -> laravel::Result<Response> {
    let intended = if *request.method() == Method::GET {
        Some(full_url(request))
    } else {
        previous_url(request)
    };
    if let Some(intended) = intended {
        request.session()?.put(INTENDED, intended);
    }

    Ok(Redirect::to(to).into_response())
}

/// The page a request asked for with its parameters in order of name: Symfony's `fullUrl()`.
fn full_url(request: &Request) -> String {
    let url = request.full_url();
    let Some((page, query)) = url.split_once('?') else {
        return url;
    };
    let mut parameters: Vec<&str> = query.split('&').collect();
    parameters.sort_by_key(|parameter| parameter.split(['=', '[']).next());

    format!("{page}?{}", parameters.join("&"))
}

/// Keeps signed-in users off the pages for guests, sending them to the dashboard: Laravel's
/// `guest` middleware.
// @parity middleware:alias:guest
#[middleware]
pub async fn redirect_if_authenticated(request: Request, next: Next) -> laravel::Result<Response> {
    if is_signed_in(&request).await? {
        return Ok(Redirect::to(laravel::url::to(auth_entry_point::HOME)).into_response());
    }

    Ok(next.run(request).await)
}

/// A soft-deleted user's session counts as a guest's, as the PHP model's scope leaves them out.
async fn is_signed_in(request: &Request) -> laravel::Result<bool> {
    Ok(current_user(request).await?.is_some_and(|user| !user.is_deleted()))
}

/// The page a non-`GET` request came from: its `Referer`, else the last page the session saw. A
/// `Referer` on another site is left out, so a sign-in never redirects off the app.
fn previous_url(request: &Request) -> Option<String> {
    let app = laravel::url::to("/");

    request
        .header("referer")
        .filter(|referer| referer.starts_with(&app))
        .map(str::to_owned)
        .or_else(|| request.session().ok()?.previous_url())
}

#[laravel::input]
struct LoginAttempt {
    email: Option<serde_json::Value>,
}

/// Fortify's `login` limiter (`throttle:login`): five attempts a minute for each email address and
/// IP address, signed in or not. The address is put in ASCII (`Str::transliterate`), so `josé` and
/// `jose` share a count, as MySQL's collation finds the same account for both.
#[middleware]
pub async fn throttle_login(mut request: Request, next: Next) -> laravel::Result<Response> {
    request.load_input().await?;

    let attempt: LoginAttempt = request.parse().unwrap_or(LoginAttempt { email: None });
    let email = attempt
        .email
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let key = login_key(email, &request.ip().to_string());

    Throttle::per_minute(5).named("login", &key).handle(request, next).await
}

/// Who a sign-in counts for. What MySQL ignores in an address is dropped, or spelling the same account
/// with more of it would be a new count each time. PHP keeps some of those characters.
/// The small letters written above others (U+0363 to U+036F) are letters to MySQL, and `ℹ` an `i`.
/// Emoji are all one `?`, as in PHP: MySQL doesn't tell them apart.
#[must_use]
pub fn login_key(email: &str, ip: &str) -> String {
    static IGNORED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"[[\p{M}\p{C}\u{6DE}\u{FC5E}-\u{FC63}\u{FCF2}-\u{FCF4}\u{FE70}-\u{FE7F}\u{FF9E}\u{FF9F}]",
            r"--[\u{363}-\u{36F}]]",
        ))
        .expect("the ignored characters")
    });
    let email = email.to_lowercase();
    let email = IGNORED
        .replace_all(&email, "")
        .replace('ℹ', "i")
        .replace(|c: char| c > '\u{FFFF}', "?");

    format!("{}|{ip}", email.ascii())
}

/// `throttle:import-column-suggestions`: twenty AI column suggestions a minute per user, in a
/// bucket of their own.
#[middleware]
pub async fn throttle_import_column_suggestions(request: Request, next: Next) -> laravel::Result<Response> {
    let key = user_key(&request).await?;

    Throttle::per_minute(20)
        .named("import-column-suggestions", &key)
        .handle(request, next)
        .await
}

/// `throttle:transaction-export`: ten CSV exports a minute per user, in a bucket of their own,
/// apart from the API routes' counter.
#[middleware]
pub async fn throttle_transaction_export(request: Request, next: Next) -> laravel::Result<Response> {
    let key = user_key(&request).await?;

    Throttle::per_minute(10)
        .named("transaction-export", &key)
        .handle(request, next)
        .await
}

/// `throttle:widget-errors`: the runtime errors the dashboard may report for one widget a minute,
/// per user and widget. It runs before the widget is bound, so the key holds the id as sent.
#[middleware]
pub async fn throttle_widget_errors(request: Request, next: Next) -> laravel::Result<Response> {
    let per_minute = laravel::config().section::<Widgets>().error_reports_per_minute;
    let key = format!(
        "{}|{}",
        user_key(&request).await?,
        request.route("widget").unwrap_or_default()
    );

    Throttle::per_minute(per_minute)
        .named("widget-errors", &key)
        .handle(request, next)
        .await
}

/// `throttle:widget-state`: 120 state writes a minute per user, every widget together.
#[middleware]
pub async fn throttle_widget_state(request: Request, next: Next) -> laravel::Result<Response> {
    let key = user_key(&request).await?;

    Throttle::per_minute(120)
        .named("widget-state", &key)
        .handle(request, next)
        .await
}

/// The `onboarding-import-link` limiter: three emailed import links an hour for each user.
#[middleware]
pub async fn throttle_onboarding_import_link(request: Request, next: Next) -> laravel::Result<Response> {
    let key = user_key(&request).await?;

    Throttle::per_hour(3)
        .named("onboarding-import-link", &key)
        .handle(request, next)
        .await
}

/// Who a named limiter keyed `by($request->user()?->getAuthIdentifier())` counts for: the signed-in
/// user, or one shared bucket (PHP's empty key) without one.
async fn user_key(request: &Request) -> laravel::Result<String> {
    Ok(current_user(request)
        .await?
        .map(|user| user.id.to_string())
        .unwrap_or_default())
}

/// Fortify's `two-factor` limiter (`throttle:two-factor`): five challenge attempts a minute for each
/// login waiting on its second factor (`login.id`). Without one, every such request shares a
/// bucket, as PHP's null key does.
#[middleware]
pub async fn throttle_two_factor(request: Request, next: Next) -> laravel::Result<Response> {
    let login_id = request
        .session()?
        .get::<String>(auth_entry_point::LOGIN_ID)
        .unwrap_or_default();

    Throttle::per_minute(5)
        .named("two-factor", &login_id)
        .handle(request, next)
        .await
}

#[laravel::input]
struct PasswordAttempt {
    password: Option<serde_json::Value>,
}

/// The `password-confirmation` limiter: six password attempts a minute for each user on the forms
/// that ask for the current password to confirm a change, sixty for the shared accounts. A request
/// without a password is never counted, and one over the limit is an error on `password`.
#[middleware]
pub async fn throttle_password_confirmation(mut request: Request, next: Next) -> laravel::Result<Response> {
    request.load_input().await?;
    let attempt: PasswordAttempt = request.parse().unwrap_or(PasswordAttempt { password: None });
    let Some(user) = current_user(&request).await? else {
        return Ok(next.run(request).await);
    };
    if !is_filled(attempt.password.as_ref()) {
        return Ok(next.run(request).await);
    }

    let per_minute = if user.is_restricted_shared_account(&Accounts::current().await?) {
        60
    } else {
        6
    };
    let throttle = Throttle::per_minute(per_minute).named("password-confirmation", &user.id.to_string());

    match throttle.attempt(&request).await? {
        Hit::Allowed { remaining } => Ok(throttle.report(next.run(request).await, remaining)),
        Hit::Throttled { retry_after, .. } => {
            let message = translate("Too many attempts. Try again in :seconds seconds.")
                .replace(":seconds", &retry_after.to_string());

            Ok(back(&request)
                .with_errors(InvalidInput::new().with("password", message))
                .into_response())
        }
    }
}

/// Laravel's `filled()`: present, and neither null nor blank text nor an empty list.
fn is_filled(value: Option<&serde_json::Value>) -> bool {
    match value {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(text)) => !text.trim().is_empty(),
        Some(serde_json::Value::Array(items)) => !items.is_empty(),
        Some(_) => true,
    }
}
