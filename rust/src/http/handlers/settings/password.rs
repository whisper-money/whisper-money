//! `App\Http\Controllers\Settings\PasswordController`: changing the password from the settings.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::http::redirects::back;
use crate::models::User;

/// The controller's inline rules: the current password, and a new one that meets
/// `Password::defaults()`, confirmed.
#[laravel::input]
#[validate(authenticated)]
pub struct PasswordUpdate {
    #[validate(required, current_password)]
    #[allow(dead_code)]
    current_password: Password,
    #[validate(required, password, confirmed)]
    password: Password,
}

// @parity route:GET /settings/password
// @parity inertia:settings/password
pub async fn edit() -> Page {
    inertia::render("settings/password", props! {})
}

/// Stores the new password and keeps this device signed in. The framework's guard signs every
/// other session out, where PHP (without `AuthenticateSession`) leaves them be.
// @parity route:PUT /settings/password
pub async fn update(auth: Auth<User>, input: ValidRequest<PasswordUpdate>) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    auth.update_password(&form.password).await?;

    Ok(back(&request))
}
