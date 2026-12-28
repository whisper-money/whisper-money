//! Asking for a password reset link.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::{ValidRequest, invalid};
use serde_json::json;

use crate::actions::password_broker::{self, Status};
use crate::http::middleware::current_language;
use crate::support::timebox;

/// Who asks for a link. The email is lowercased before the user is looked up.
#[laravel::input]
#[validate(anyone)]
pub struct ResetLinkRequest {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
}

pub async fn create(session: Session) -> Page {
    inertia::render(
        "auth/forgot-password",
        props! { "status" => session.get::<String>("status") },
    )
}

/// Sends the link. An address with no account, or one that got a link in the last minute, gets a
/// validation error saying so.
pub async fn store(input: ValidRequest<ResetLinkRequest>) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let status = timebox::call(password_broker::send_reset_link(&form.email), |_| false).await?;
    let message = status.message(&current_language());

    if status != Status::ResetLinkSent {
        invalid!(email => message);
    }

    if request.wants_json() {
        return Ok(Json(json!({ "message": message })).into_response());
    }

    Ok(Redirect::back().with("status", message).into_response())
}
