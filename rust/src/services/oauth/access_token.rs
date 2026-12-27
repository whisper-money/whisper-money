//! Passport's access tokens: RS256 JWTs whose `jti` names a row of `oauth_access_tokens`, which is
//! what revokes them.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db::{self, col};
use laravel::str::Uuid;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::keys;
use crate::enums::OAuthScope;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

/// The user provider of PHP's `api` guard. A client bound to another one can't authenticate here.
const USER_PROVIDER: &str = "users";

/// A live access token, with the user who approved it and the client it was issued to.
#[derive(Clone, Debug)]
pub struct AccessToken {
    pub user: User,
    pub client_id: String,
    scopes: Vec<String>,
}

/// The part of a JWT that says how it is signed.
#[derive(Deserialize)]
pub(super) struct Header {
    pub alg: String,
}

/// What Passport writes in a token. The times are Unix seconds with microseconds.
#[derive(Deserialize)]
struct Claims {
    aud: Audience,
    jti: String,
    iat: f64,
    nbf: f64,
    exp: f64,
    sub: String,
    #[serde(default)]
    scopes: Vec<String>,
}

/// `aud` is a string for one audience, a list for several; the client is the first.
#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

impl Audience {
    fn client_id(self) -> Option<String> {
        match self {
            Self::One(client_id) => Some(client_id),
            Self::Many(client_ids) => client_ids.into_iter().next(),
        }
    }
}

impl AccessToken {
    /// `TokenGuard::authenticateViaBearerToken()`: the token a bearer is, or none when it isn't a
    /// JWT this server signed, is out of its dates, was revoked, or its client or user is gone.
    ///
    /// # Errors
    ///
    /// Fails when the public key or the database can't be read.
    pub async fn authenticate(bearer: &str) -> laravel::Result<Option<Self>> {
        let Some(claims) = verified_claims(bearer)? else {
            return Ok(None);
        };
        let (Some(client_id), Ok(user_id)) = (claims.aud.client_id(), claims.sub.parse::<Uuid>()) else {
            return Ok(None);
        };
        if !is_live(&claims.jti).await? || !is_active_client(&client_id).await? {
            return Ok(None);
        }

        let user = User::first_where(User::id.eq(user_id) & User::not_deleted()).await?;

        Ok(user.map(|user| Self {
            user,
            client_id,
            scopes: claims.scopes,
        }))
    }

    #[must_use]
    pub fn has_scope(&self, scope: OAuthScope) -> bool {
        self.scopes.iter().any(|held| held == scope.value())
    }

    /// Passport's `can()`: the scope itself, or the `*` wildcard, which grants every scope.
    #[must_use]
    pub fn can(&self, scope: OAuthScope) -> bool {
        self.has_scope(scope) || self.scopes.iter().any(|held| held == "*")
    }
}

/// The claims of a JWT signed with our key and within its dates. A bearer that isn't an RS256 JWT is
/// turned away before the key is read.
fn verified_claims(jwt: &str) -> laravel::Result<Option<Claims>> {
    let Some((signed, signature)) = jwt.trim().rsplit_once('.') else {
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
    if header.alg != "RS256" || keys::public_key()?.verify(signed.as_bytes(), &signature).is_err() {
        return Ok(None);
    }

    #[allow(clippy::cast_precision_loss, reason = "microseconds of this era fit an f64 exactly")]
    let now = laravel::now().timestamp().as_microsecond() as f64 / 1e6;

    Ok((claims.iat <= now && claims.nbf <= now && now < claims.exp).then_some(claims))
}

/// A part of a JWT.
pub(super) fn json_part<T: DeserializeOwned>(part: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}

/// `AccessTokenRepository::isAccessTokenRevoked()`, the other way round: a token whose row is gone
/// counts as revoked.
async fn is_live(token_id: &str) -> laravel::Result<bool> {
    db::table("oauth_access_tokens")
        .filter(col("id").eq(token_id) & col("revoked").eq(false))
        .exists()
        .await
}

async fn is_active_client(client_id: &str) -> laravel::Result<bool> {
    let provider = col("provider");

    db::table("oauth_clients")
        .filter(
            col("id").eq(client_id)
                & col("revoked").eq(false)
                & (provider.is_null() | col("provider").is_in(["", USER_PROVIDER])),
        )
        .exists()
        .await
}
