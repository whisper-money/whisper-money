//! Resetting a forgotten password with the emailed link: Fortify's `NewPasswordController`, with
//! the PHP app's reset password view and `ResetUserPassword`.

use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{ValidRequest, invalid};
use serde_json::{Value, json};

use crate::actions::password_broker::{self, Status};
use crate::http::middleware::current_language;
use crate::support::timebox;

/// The address the link was sent to, which the form starts with.
#[laravel::query]
pub struct ResetLink {
    email: Option<Value>,
}

/// What Fortify checks before it asks the broker. Fortify lowercases the email first.
#[laravel::input]
#[validate(anyone)]
pub struct ResetRequest {
    #[validate(required)]
    token: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    #[allow(dead_code)]
    password: String,
}

/// `ResetUserPassword`'s rules, checked once the token is known to be good, as PHP does.
#[laravel::input]
#[validate(anyone)]
pub struct NewPassword {
    #[validate(required, password, confirmed)]
    password: Password,
}

// @parity route:GET /reset-password/{token}
// @parity inertia:auth/reset-password
pub async fn create(Params(token): Params<String>, Query(link): Query<ResetLink>) -> Page {
    inertia::render(
        "auth/reset-password",
        props! { "email" => link.email, "token" => token },
    )
}

/// Stores the new password and sends the user to sign in with it. A bad or expired token, or an
/// unknown address, is a validation error on `email`.
// @parity route:POST /reset-password
pub async fn store(input: ValidRequest<ResetRequest>) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let language = current_language();

    let reset = async {
        let user = match password_broker::validate_reset(&form.email, &form.token).await? {
            Ok(user) => user,
            Err(status) => return Ok(status),
        };
        let new_password: NewPassword = request.validate().await?;

        password_broker::reset(user, &new_password.password).await
    };
    let status = timebox::call(reset, |status| *status == Status::PasswordReset).await?;
    let message = status.message(&language);

    if status != Status::PasswordReset {
        invalid!(email => message);
    }

    if request.wants_json() {
        return Ok(Json(json!({ "message": message })).into_response());
    }

    Ok(Redirect::to(laravel::url::to("/login"))
        .with("status", message)
        .into_response())
}
