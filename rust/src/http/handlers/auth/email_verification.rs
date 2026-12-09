//! Verifying the email address: Fortify's `EmailVerificationPromptController`,
//! `EmailVerificationNotificationController` and `VerifyEmailController`, and the PHP app's own
//! `Auth\VerifyEmailController`, which the emailed link opens.

use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::session::Session;
use laravel::str::Uuid;
use subtle::ConstantTimeEq;

use crate::events::Verified;
use crate::http::auth_entry_point::{HOME, redirect_to_intended_or};
use crate::http::current_user;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::notifications::{VerifyEmailNotification, email_hash};

/// Where a verified link sends a signed-in user when nothing was intended: Fortify's
/// `email-verification` redirect.
const VERIFIED_HOME: &str = "/dashboard?verified=1";

/// The status Fortify flashes once it sent a new link, which the page reads as a key.
const LINK_SENT: &str = "verification-link-sent";

// @parity route:GET /email/verify
// @parity inertia:auth/verify-email
pub async fn notice(user: Authenticated<User>, session: Session) -> laravel::Result<Response> {
    if user.email_verified_at.is_some() {
        return redirect_to_intended_or(&session, HOME);
    }

    let page: Page = inertia::render(
        "auth/verify-email",
        props! { "status" => session.get::<String>("status") },
    );

    Ok(page.into_response())
}

/// Sends a new link, unless the address is verified already.
// @parity route:POST /email/verification-notification
pub async fn store(user: Authenticated<User>, request: Request) -> laravel::Result<Response> {
    if user.email_verified_at.is_some() {
        if request.wants_json() {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }

        return redirect_to_intended_or(request.session()?, HOME);
    }

    send_verification_link(&user).await?;

    if request.wants_json() {
        return Ok((StatusCode::ACCEPTED, Json("")).into_response());
    }

    Ok(Redirect::back().with("status", LINK_SENT).into_response())
}

/// Verifies the signed-in user's address with a link signed for them: Fortify's route, which the
/// PHP app's emails no longer link to. A link for someone else, or for another address, is a `403`.
// @parity route:GET /email/verify/{id}/{hash}
pub async fn verify(user: Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let user = user.0;
    let is_theirs =
        matches(request.route("id"), &user.id.to_string()) & matches(request.route("hash"), &email_hash(&user.email));

    if !is_theirs {
        return Err(laravel::abort(403));
    }

    mark_as_verified(user).await?;

    if request.wants_json() {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    redirect_to_intended_or(request.session()?, VERIFIED_HOME)
}

/// Verifies the address the signed link names, signed in or not, so the link works in a browser
/// the user never signed in on. The user it was for continues to the app; anyone else goes to the
/// login form.
// @parity route:GET /verify-email/{id}/{hash}
pub async fn verify_public(request: Request) -> laravel::Result<Response> {
    let user = match request.route("id").and_then(|id| id.parse::<Uuid>().ok()) {
        Some(id) => {
            User::query()
                .filter(User::id.eq(id) & User::not_deleted())
                .first()
                .await?
        }
        None => None,
    };
    let Some(user) = user.filter(|user| matches(request.route("hash"), &email_hash(&user.email))) else {
        return Err(laravel::abort(403));
    };
    let user_id = user.id;

    mark_as_verified(user).await?;

    if current_user(&request)
        .await?
        .is_some_and(|current| current.id == user_id)
    {
        return redirect_to_intended_or(request.session()?, VERIFIED_HOME);
    }

    let status = Translations::of(&current_language()).get("Your email has been verified. You can now sign in.");

    Ok(Redirect::to(laravel::url::to("/login"))
        .with("status", status)
        .into_response())
}

/// Emails the user a link that verifies their address, unless mail can't reach them:
/// `User::sendEmailVerificationNotification()`.
///
/// # Errors
///
/// Fails when the link can't be signed or the email can't be sent.
pub async fn send_verification_link(user: &User) -> laravel::Result<()> {
    if !user.can_receive_emails().await? {
        return Ok(());
    }

    let notification = VerifyEmailNotification::for_user(user).await?;

    laravel::notification::to(user).send(notification).await
}

/// Stamps `email_verified_at` and dispatches `Verified`, once: `markEmailAsVerified()`.
async fn mark_as_verified(mut user: User) -> laravel::Result<()> {
    if user.email_verified_at.is_some() {
        return Ok(());
    }

    update!(user {
        email_verified_at: Some(laravel::now().timestamp())
    })
    .await?;

    Verified { user }.dispatch().await
}

/// `hash_equals()`: a route parameter against what it should be, in constant time.
fn matches(given: Option<&str>, expected: &str) -> bool {
    bool::from(given.unwrap_or_default().as_bytes().ct_eq(expected.as_bytes()))
}
