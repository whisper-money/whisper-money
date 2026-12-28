//! Issuing what a client is handed: authorization codes, access tokens and refresh tokens, each with
//! the row that can revoke it.

use laravel::db::{self, values};
use laravel::prelude::*;
use laravel::time::{Timestamp, tz};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::authorization::AuthorizationRequest;
use super::clients::Client;
use super::{defuse, keys};
use crate::support::dates::{add_months_overflowing, utc};
use crate::support::{json_encoding, rs256};

/// Passport's `expires_at` for a code; tokens last a year.
const CODE_LIFETIME_MINUTES: i64 = 10;

/// What an authorization code holds, encrypted.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CodePayload {
    pub client_id: String,
    pub redirect_uri: Option<String>,
    pub auth_code_id: String,
    pub scopes: Vec<String>,
    pub user_id: String,
    pub expire_time: i64,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
}

/// What a refresh token holds, encrypted.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RefreshPayload {
    pub client_id: String,
    pub refresh_token_id: String,
    pub access_token_id: String,
    pub scopes: Vec<String>,
    pub user_id: Option<String>,
    pub expire_time: i64,
}

/// The token endpoint's answer.
#[derive(Debug, Serialize)]
pub struct IssuedTokens {
    token_type: &'static str,
    expires_in: i64,
    access_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
}

/// Seals a payload as League does: PHP's JSON, encrypted with `APP_KEY`.
async fn seal(payload: &impl Serialize) -> laravel::Result<String> {
    let (payload, key) = (payload_json(payload)?, keys::encryption_key()?);

    off_the_executor(move || defuse::encrypt(&payload, &key)).await?
}

/// Deriving the key takes 100,000 rounds, too long to hold up the other requests.
async fn off_the_executor<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> laravel::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

/// A payload as PHP's `json_encode()` writes it.
///
/// # Errors
///
/// Fails when the payload isn't JSON.
pub fn payload_json(payload: &impl Serialize) -> laravel::Result<String> {
    let payload = serde_json::to_value(payload).map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(json_encoding::encode(&payload))
}

/// The JSON either backend sealed, or none for anything else.
///
/// # Errors
///
/// Fails when the app has no key.
pub async fn open(sealed: &str) -> laravel::Result<Option<Value>> {
    let (sealed, key) = (sealed.to_owned(), keys::encryption_key()?);
    let payload = off_the_executor(move || defuse::decrypt(&sealed, &key)).await?;

    Ok(payload.and_then(|payload| serde_json::from_str(&payload).ok()))
}

/// Issues the code that lets the client of an approved request act for this user.
///
/// # Errors
///
/// Fails when the code can't be written.
pub async fn issue_code(request: &AuthorizationRequest, user_id: &str) -> laravel::Result<String> {
    let id = random_id()?;
    let expires_at = laravel::now().timestamp() + CODE_LIFETIME_MINUTES.minutes();
    db::table("oauth_auth_codes")
        .insert(values! {
            id: id.as_str(),
            user_id: user_id,
            client_id: request.client_id.as_str(),
            scopes: json!(request.scopes).to_string(),
            revoked: false,
            expires_at: expires_at,
        })
        .await?;

    seal(&CodePayload {
        client_id: request.client_id.clone(),
        redirect_uri: request.redirect_uri.clone(),
        auth_code_id: id,
        scopes: request.scopes.clone(),
        user_id: user_id.to_owned(),
        expire_time: expires_at.as_second(),
        code_challenge: request.code_challenge.clone(),
        code_challenge_method: request.code_challenge_method.clone(),
    })
    .await
}

/// Issues an access token and, to a client that may refresh it, its refresh token. Without a user
/// the token stands for the client itself, and can't be refreshed.
///
/// # Errors
///
/// Fails when a token can't be signed or written.
pub async fn issue(client: &Client, user_id: Option<&str>, scopes: &[String]) -> laravel::Result<IssuedTokens> {
    let id = random_id()?;
    let now = laravel::now().timestamp();
    let expires_at = a_year_after(now);
    let claims = claims(&client.id, &id, now, expires_at, user_id.unwrap_or(&client.id), scopes);
    let access_token = sign(&claims)?;
    db::table("oauth_access_tokens")
        .insert(values! {
            id: id.as_str(),
            user_id: user_id,
            client_id: client.id.as_str(),
            scopes: json!(scopes).to_string(),
            revoked: false,
            created_at: now,
            updated_at: now,
            expires_at: expires_at,
        })
        .await?;

    let refresh_token = match user_id {
        Some(user_id) if client.supports("refresh_token") => {
            let refresh_token_id = random_id()?;
            db::table("oauth_refresh_tokens")
                .insert(values! {
                    id: refresh_token_id.as_str(),
                    access_token_id: id.as_str(),
                    revoked: false,
                    expires_at: expires_at,
                })
                .await?;

            Some(
                seal(&RefreshPayload {
                    client_id: client.id.clone(),
                    refresh_token_id,
                    access_token_id: id,
                    scopes: scopes.to_vec(),
                    user_id: Some(user_id.to_owned()),
                    expire_time: expires_at.as_second(),
                })
                .await?,
            )
        }
        _ => None,
    };

    Ok(IssuedTokens {
        token_type: "Bearer",
        expires_in: expires_at.as_second() - now.as_second(),
        access_token,
        refresh_token,
    })
}

/// The claims of an access token, as Passport's JWT library writes them.
#[must_use]
pub fn claims(
    client_id: &str,
    id: &str,
    issued_at: Timestamp,
    expires_at: Timestamp,
    subject: &str,
    scopes: &[String],
) -> String {
    json!({
        "aud": client_id,
        "jti": id,
        "iat": numeric_date(issued_at),
        "nbf": numeric_date(issued_at),
        "exp": numeric_date(expires_at),
        "sub": subject,
        "scopes": scopes,
    })
    .to_string()
}

/// Unix seconds, with the microseconds as decimals unless there are none.
fn numeric_date(at: Timestamp) -> Value {
    let microseconds = at.as_microsecond();
    if microseconds % 1_000_000 == 0 {
        return json!(microseconds / 1_000_000);
    }

    #[allow(clippy::cast_precision_loss, reason = "microseconds of this era fit an f64 exactly")]
    let seconds = microseconds as f64 / 1e6;

    json!(seconds)
}

/// The JWT of these claims, signed with RS256.
fn sign(claims: &str) -> laravel::Result<String> {
    rs256::jwt(&keys::private_key()?, r#"{"typ":"JWT","alg":"RS256"}"#, claims)
        .ok_or_else(|| laravel::Error::msg("The OAuth private key could not sign the token"))
}

/// `DateInterval('P1Y')`, for which 29 February is followed by 1 March.
fn a_year_after(at: Timestamp) -> Timestamp {
    let at = at.to_zoned_datetime(tz::TimeZone::UTC).datetime();

    utc(add_months_overflowing(at.date(), 12).to_datetime(at.time()))
}

/// `generateUniqueIdentifier()`: 40 random bytes in hex.
fn random_id() -> laravel::Result<String> {
    let mut bytes = [0; 40];
    getrandom::fill(&mut bytes).map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(hex::encode(bytes))
}
