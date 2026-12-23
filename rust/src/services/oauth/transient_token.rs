//! Passport's `laravel_token` cookie (`ApiTokenCookieFactory`): a JWT that stands for the session's
//! user, tied to its CSRF token. `/oauth/token/refresh` sets it, and `/mcp/oauth` takes it in place
//! of a bearer token.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::cookie::Cookie;
use laravel::crypt;
use laravel::prelude::*;
use laravel::session::Session;
use laravel::str::Uuid;
use ring::hmac;
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq;

use super::access_token::{Header, json_part};
use super::keys;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

pub const TRANSIENT_TOKEN_COOKIE: &str = "laravel_token";

/// The hex HMAC-SHA1 and the `|` that `CookieValuePrefix` puts before a cookie's value.
const COOKIE_PREFIX_LENGTH: usize = 41;

#[derive(Deserialize)]
struct Claims {
    sub: String,
    csrf: String,
    exp: i64,
}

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

/// `TokenGuard::authenticateViaCookie()`: the user of the request's cookie, when the request also
/// carries the CSRF token it was made for. The route has to be outside the `web` group, whose
/// cookies are already decrypted.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn authenticate(request: &Request) -> laravel::Result<Option<User>> {
    let Some(jwt) = request
        .cookie(TRANSIENT_TOKEN_COOKIE)
        .and_then(|cookie| decrypted(&cookie))
    else {
        return Ok(None);
    };
    let Some(claims) = verified_claims(&jwt)? else {
        return Ok(None);
    };
    let (Some(csrf), Ok(user_id)) = (csrf_token_of(request), claims.sub.parse::<Uuid>()) else {
        return Ok(None);
    };
    if !bool::from(claims.csrf.as_bytes().ct_eq(csrf.as_bytes())) {
        return Ok(None);
    }

    User::first_where(User::id.eq(user_id) & User::not_deleted()).await
}

/// `PassportServiceProvider::deleteCookieOnLogout()`: the answer to a request that signed its user
/// out, which also forgets the cookie if the browser had it. PHP listens for the sign-out; here every
/// `auth.logout()` needs this.
pub fn forget(request: &Request, response: Response) -> Response {
    if request.cookie(TRANSIENT_TOKEN_COOKIE).is_none() {
        return response;
    }

    response.without_cookie(TRANSIENT_TOKEN_COOKIE)
}

/// A cookie's value as `EncryptCookies` wrote it.
fn decrypted(cookie: &str) -> Option<String> {
    let value = crypt::decrypt_string(cookie).ok()?;

    value.get(COOKIE_PREFIX_LENGTH..).map(str::to_owned)
}

/// The claims of an unexpired HS256 JWT signed with the app's key.
fn verified_claims(jwt: &str) -> laravel::Result<Option<Claims>> {
    let Some((signed, signature)) = jwt.rsplit_once('.') else {
        return Ok(None);
    };
    let Some((header, claims)) = signed.split_once('.') else {
        return Ok(None);
    };
    let (Some(header), Some(claims), Ok(signature)) = (
        json_part::<Header>(header),
        json_part::<Claims>(claims),
        URL_SAFE_NO_PAD.decode(signature),
    ) else {
        return Ok(None);
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, &keys::encryption_key()?);
    let is_ours = header.alg == "HS256" && hmac::verify(&key, signed.as_bytes(), &signature).is_ok();

    Ok((is_ours && laravel::now().timestamp().as_second() < claims.exp).then_some(claims))
}

/// `TokenGuard::getTokenFromRequest()`: the `X-CSRF-TOKEN` header, or the `XSRF-TOKEN` cookie sent
/// back in `X-XSRF-TOKEN`.
fn csrf_token_of(request: &Request) -> Option<String> {
    request
        .header("x-csrf-token")
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .or_else(|| decrypted(request.header("x-xsrf-token")?))
}
