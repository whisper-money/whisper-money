use hmac::{Hmac, KeyInit, Mac};
use laravel::auth::Auth;
use laravel::http::{Next, middleware};
use laravel::prelude::*;
use laravel::str::Uuid;
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::models::User;
use crate::models::concerns::SoftDeletes;

/// The cookie the PHP app kept "remember me" in: `remember_web_` and the SHA-1 of its guard's class
/// name.
pub const LEGACY_REMEMBER_COOKIE: &str = "remember_web_59ba36addc2b2f9401580f014c7f58ea4e30989d";

/// Signs a guest in with the "remember me" cookie the PHP app gave them, so nobody who asked to be
/// remembered is signed out. The cookie is traded for the session guard's own. It goes even when
/// somebody is signed in already: left there, their signing out would sign in whoever it remembers.
///
/// `EncryptCookies` has already decrypted it, as the PHP app encrypted cookies the same way, and
/// dropped it if it was tampered with. Remembering a user skips the two-factor challenge: they
/// passed it when the cookie was made.
#[middleware]
pub async fn accept_legacy_remember_cookie(
    auth: Auth<User>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    let Some(recaller) = request.cookie(LEGACY_REMEMBER_COOKIE) else {
        return Ok(next.run(request).await);
    };

    if !auth.check().await?
        && let Some(user) = user_from_recaller(&recaller).await?
    {
        auth.login(&user).remember(true).await?;
    }

    Ok(next.run(request).await.without_cookie(LEGACY_REMEMBER_COOKIE))
}

/// The user of an `id|token|password hash`, when both the token and the password are still theirs.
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
    // Older cookies of the PHP app hold the password hash itself, not signed.
    let password = user.password.as_str();
    let has_password = equals(&hash_password_for_cookie(password), hash) || equals(password, hash);

    Ok((has_token && has_password).then_some(user))
}

/// The password hash as those cookies hold it, signed. The key is `app.key` as configured,
/// `base64:` included.
fn hash_password_for_cookie(password_hash: &str) -> String {
    let config = laravel::config();
    let key = config.app.key.as_deref().unwrap_or_default();
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any size");
    mac.update(password_hash.as_bytes());

    hex::encode(mac.finalize().into_bytes())
}

/// Whether the two texts are equal, compared in constant time.
fn equals(known: &str, given: &str) -> bool {
    known.as_bytes().ct_eq(given.as_bytes()).into()
}
