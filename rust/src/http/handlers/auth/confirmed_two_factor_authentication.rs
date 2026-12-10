//! Confirming two-factor with a code from the authenticator app: Fortify's
//! `ConfirmedTwoFactorAuthenticationController`.

use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest};
use serde_json::Value;

use super::done;
use crate::actions::two_factor;
use crate::models::User;

#[laravel::input]
#[validate(anyone)]
pub struct Confirmation {
    code: Option<Value>,
}

/// Turns two-factor on when the code is right. A wrong one is an error of the
/// `confirmTwoFactorAuthentication` form, as Fortify names its error bag.
// @parity route:POST /user/confirmed-two-factor-authentication
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<Confirmation>,
) -> laravel::Result<Response> {
    let (confirmation, request) = input.into_parts();
    // PHP reads the input untyped and casts it, so a code sent as a JSON number counts too.
    let code = match confirmation.code {
        Some(Value::String(code)) => Some(code),
        Some(Value::Number(code)) => Some(code.to_string()),
        _ => None,
    };

    if !two_factor::confirm(&mut user, code.as_deref()).await? {
        return Err(InvalidInput::new()
            .with("code", "The provided two factor authentication code was invalid.")
            .for_form("confirmTwoFactorAuthentication")
            .into());
    }

    Ok(done(&request, "two-factor-authentication-confirmed"))
}
