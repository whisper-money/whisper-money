//! Fortify's routes, as the PHP app configures them (`config/fortify.php`,
//! `FortifyServiceProvider`).

pub mod confirmed_two_factor_authentication;
pub mod email_verification;
pub mod new_password;
pub mod password_confirmation;
pub mod password_reset_link;
pub mod recovery_codes;
pub mod registration;
pub mod session;
pub mod two_factor_authentication;
pub mod two_factor_challenge;
pub mod two_factor_qr_code;
pub mod two_factor_secret_key;

use laravel::auth::Auth;
use laravel::prelude::*;

use crate::events::Login;
use crate::models::User;

/// Logs the user in through the session guard, which gives the session a new ID, and dispatches
/// `Login`, as Laravel's `SessionGuard::login()` does.
pub(crate) async fn log_in(auth: &Auth<User>, user: User, remember: bool) -> laravel::Result<()> {
    auth.login(&user).remember(remember).await?;

    Login {
        guard: "web".to_owned(),
        user,
        remember,
    }
    .dispatch()
    .await
}

/// Fortify's responses to the two-factor settings actions: an empty `200` for JSON, else back
/// with the action's `status`.
fn done(request: &Request, status: &'static str) -> Response {
    if request.wants_json() {
        return Json("").into_response();
    }

    Redirect::back().with("status", status).into_response()
}
