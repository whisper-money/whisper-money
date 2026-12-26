use hmac::{Hmac, KeyInit, Mac};
use laravel::auth::Auth;
use laravel::http::{Next, middleware};
use laravel::prelude::*;
use laravel::str::Uuid;
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::http::handlers::auth::log_in;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

/// `SessionGuard::getRecallerName()`: `remember_web_` and the SHA-1 of the guard's class name.
pub const PHP_REMEMBER_COOKIE: &str = "remember_web_59ba36addc2b2f9401580f014c7f58ea4e30989d";

/// Signs a guest in with the "remember me" cookie the PHP app gave them, so the cutover signs nobody
/// out who asked to be remembered. The cookie is traded for the session guard's own. It goes even when
/// somebody is signed in already: left there, their signing out would sign in whoever it remembers.
///
/// `EncryptCookies` has already decrypted it, as PHP encrypts cookies the same way, and dropped it if
/// it was tampered with. As in PHP, remembering a user skips the two-factor challenge: they passed
/// it when the cookie was made.
#[middleware]
pub async fn accept_php_remember_cookie(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    let Some(recaller) = request.cookie(PHP_REMEMBER_COOKIE) else {
        return Ok(next.run(request).await);
    };

    if !auth.check().await?
        && let Some(user) = user_from_recaller(&recaller).await?
    {
        log_in(&auth, user, true).await?;
    }

    Ok(next.run(request).await.without_cookie(PHP_REMEMBER_COOKIE))
}

/// `SessionGuard::userFromRecaller()`: the user of an `id|token|password hash`, when both the token
/// and the password are still theirs.
async fn user_from_recaller(recaller: &str) -> laravel::Result<Option<User>> {
    let mut segments = recaller.split('|');
    let (Some(id), Some(token), Some(hash)) = (segments.next(), segments.next(), segments.next()) else {
        return Ok(None);
    };
    let Ok(id) = id.parse::<Uuid>() else {
        return Ok(None);
    };
    let Some(user) = User::first_where(User::id.eq(id) & User::not_deleted()).await? else {
        return Ok(None);
    };

    let has_token = user
        .remember_token
        .as_ref()
        .is_some_and(|remembered| !remembered.as_str().is_empty() && equals(remembered.as_str(), token));
    // PHP also takes the bare password hash, which its cookies held before Laravel signed it.
    let password = user.password.as_str();
    let has_password = equals(&hash_password_for_cookie(password), hash) || equals(password, hash);

    Ok((has_token && has_password).then_some(user))
}

/// `SessionGuard::hashPasswordForCookie()`. Its key is `app.key` as configured, `base64:` included.
fn hash_password_for_cookie(password_hash: &str) -> String {
    let config = laravel::config();
    let key = config.app.key.as_deref().unwrap_or_default();
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any size");
    mac.update(password_hash.as_bytes());

    hex::encode(mac.finalize().into_bytes())
}

/// PHP's `hash_equals()`.
fn equals(known: &str, given: &str) -> bool {
    known.as_bytes().ct_eq(given.as_bytes()).into()
}
