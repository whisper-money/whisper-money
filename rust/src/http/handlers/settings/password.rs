//! `App\Http\Controllers\Settings\PasswordController`: changing the password from the settings.

use laravel::auth::RememberToken;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{Rules, ValidRequest, ValidatesRequest};

use crate::http::redirects::back;
use crate::http::session_users::CurrentPassword;
use crate::models::User;

/// The controller's inline rules: the current password, and a new one that meets
/// `Password::defaults()`, confirmed.
#[laravel::input]
pub struct PasswordUpdate {
    #[validate(required)]
    #[allow(dead_code)]
    current_password: Password,
    #[validate(required, password, confirmed)]
    password: Password,
}

impl ValidatesRequest for PasswordUpdate {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("current_password", [CurrentPassword::of(request).await?]))
    }
}

// @parity route:GET /settings/password
// @parity inertia:settings/password
pub async fn edit() -> Page {
    inertia::render("settings/password", props! {})
}

/// Stores the new password. The sessions of every device stay signed in and their remember cookies
/// stop working, as in PHP (`http::session_users`).
// @parity route:PUT /settings/password
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<PasswordUpdate>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    update!(user {
        password: &form.password,
        remember_token: Some(RememberToken(laravel::str::random(60))),
    })
    .await?;

    Ok(back(&request))
}
