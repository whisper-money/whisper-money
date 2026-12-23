//! Passport's `laravel_token` cookie (`ApiTokenCookieFactory`): a JWT that stands for the session's
//! user, tied to its CSRF token.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::cookie::Cookie;
use laravel::prelude::*;
use laravel::session::Session;
use ring::hmac;
use serde_json::json;

use super::keys;

pub const TRANSIENT_TOKEN_COOKIE: &str = "laravel_token";

/// The cookie, which lasts as long as an idle session. It takes the session cookie's path, domain,
/// `Secure` and `SameSite` and is `HttpOnly`, as PHP's.
///
/// # Errors
///
/// Fails when the app has no key.
pub fn cookie(user_id: &str, session: &Session) -> laravel::Result<Cookie> {
    let lifetime = i64::try_from(laravel::config().session.lifetime.as_secs()).unwrap_or(i64::MAX);
    let claims = json!({
        "sub": user_id,
        "csrf": session.token(),
        "exp": laravel::now().timestamp().as_second() + lifetime,
    });
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"HS256"}"#),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let key = hmac::Key::new(hmac::HMAC_SHA256, &keys::encryption_key()?);
    let signature = URL_SAFE_NO_PAD.encode(hmac::sign(&key, signed.as_bytes()));

    Ok(Cookie::new(TRANSIENT_TOKEN_COOKIE, format!("{signed}.{signature}")).max_age(lifetime.seconds()))
}
