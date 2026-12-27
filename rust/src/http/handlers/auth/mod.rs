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

use laravel::prelude::*;

/// Fortify's responses to the two-factor settings actions: an empty `200` for JSON, else back
/// with the action's `status`.
fn done(request: &Request, status: &'static str) -> Response {
    if request.wants_json() {
        return Json("").into_response();
    }

    Redirect::back().with("status", status).into_response()
}
