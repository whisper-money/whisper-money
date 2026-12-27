//! The token endpoint's grants: League's `AuthCodeGrant`, `RefreshTokenGrant` and
//! `ClientCredentialsGrant`, checking in their order.
//!
//! PHP reads whether a code or refresh token was used and marks it in separate steps, so two requests
//! at once could both spend it. Here marking it is what claims it, in the transaction that issues the
//! new tokens.

use base64::Engine;
use base64::alphabet;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, URL_SAFE_NO_PAD};
use laravel::db::{self, col, values};
use ring::digest;
use subtle::ConstantTimeEq;

use super::DEADLOCK_ATTEMPTS;
use super::authorization::PKCE;
use super::clients::Client;
use super::known_scopes;
use super::parameters::Parameters;
use super::refusal::{Failure, Refusal};
use super::tokens::{self, CodePayload, IssuedTokens, RefreshPayload};
use crate::enums::OAuthScope;

const CODE_REVOKED: &str = "Authorization code has been revoked";
const REFRESH_TOKEN_REVOKED: &str = "Token has been revoked";

/// Answers a token request: `respondToAccessTokenRequest()`.
///
/// # Errors
///
/// Refuses an invalid request, and fails when the tokens can't be read or written.
pub async fn respond(parameters: &Parameters, authorization: Option<&str>) -> Result<IssuedTokens, Failure> {
    let grant_type = parameters.get("grant_type").ok().flatten().unwrap_or_default();

    match grant_type.as_str() {
        "authorization_code" => {
            let client = authenticated_client(parameters, authorization, &grant_type).await?;
            exchange_code(parameters, &client).await
        }
        "refresh_token" => {
            let client = authenticated_client(parameters, authorization, &grant_type).await?;
            refresh(parameters, &client).await
        }
        "client_credentials" => {
            let client = authenticated_client(parameters, authorization, &grant_type).await?;
            if !client.is_confidential() {
                return Err(Refusal::invalid_client().into());
            }
            let scopes = parameters
                .get("scope")?
                .unwrap_or_else(|| OAuthScope::Mcp.value().to_owned());

            Ok(tokens::issue(&client, None, &known_scopes(&scopes, None)?).await?)
        }
        _ => Err(Refusal::unsupported_grant_type().into()),
    }
}

/// `validateClient()`: the client the request names, in its body or in Basic credentials, which has
/// to prove it holds its secret if it was given one.
async fn authenticated_client(
    parameters: &Parameters,
    authorization: Option<&str>,
    grant_type: &str,
) -> Result<Client, Failure> {
    let (basic_id, basic_secret) = authorization.and_then(basic_credentials).unzip();
    let id = parameters
        .get("client_id")?
        .or(basic_id)
        .ok_or_else(|| Refusal::invalid_parameter("client_id"))?;
    let secret = parameters.get("client_secret")?.or(basic_secret).unwrap_or_default();

    let client = Client::find_active(&id).await?.ok_or_else(Refusal::invalid_client)?;
    if !client.supports(grant_type) {
        return Err(Refusal::unauthorized_client().into());
    }
    if client.is_confidential() {
        if secret.is_empty() {
            return Err(Refusal::invalid_parameter("client_secret").into());
        }
        if !client.has_secret(&secret).await {
            return Err(Refusal::invalid_client().into());
        }
    }

    Ok(client)
}

/// PHP's strict `base64_decode()`, which takes the padding or leaves it.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// The client ID and secret of an `Authorization: Basic` header.
fn basic_credentials(authorization: &str) -> Option<(String, String)> {
    let (scheme, encoded) = authorization.split_at_checked(6)?;
    if !scheme.eq_ignore_ascii_case("Basic ") {
        return None;
    }
    let decoded = String::from_utf8(BASE64.decode(encoded.trim()).ok()?).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    let (id, secret) = (id.trim(), secret.trim());

    (!id.is_empty()).then(|| (id.to_owned(), secret.to_owned()))
}

async fn exchange_code(parameters: &Parameters, client: &Client) -> Result<IssuedTokens, Failure> {
    let code = parameters.require("code")?;
    let Some(payload) = tokens::open(&code).await? else {
        return Err(Refusal::invalid_grant("Cannot validate the provided authorization code").into());
    };
    let Ok(code) = serde_json::from_value::<CodePayload>(payload) else {
        return Err(Refusal::invalid_request("Authorization code malformed").into());
    };

    if laravel::now().timestamp().as_second() > code.expire_time {
        return Err(Refusal::invalid_grant("Authorization code has expired").into());
    }
    if !is_unspent("oauth_auth_codes", &code.auth_code_id).await? {
        return Err(Refusal::invalid_grant(CODE_REVOKED).into());
    }
    if code.client_id != client.id {
        return Err(Refusal::invalid_request("Authorization code was not issued to this client").into());
    }
    match (&code.redirect_uri, parameters.get("redirect_uri")?) {
        (Some(_), None) => return Err(Refusal::invalid_parameter("redirect_uri").into()),
        (expected, Some(sent)) if expected.as_ref() != Some(&sent) => {
            return Err(Refusal::invalid_request("Invalid redirect URI").into());
        }
        _ => {}
    }
    verify_challenge(&code, parameters.get("code_verifier")?)?;

    let scopes = without_wildcard(code.scopes);
    let issued = db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        if !spend("oauth_auth_codes", &code.auth_code_id).await? {
            return Ok(None);
        }

        tokens::issue(client, Some(&code.user_id), &scopes).await.map(Some)
    })
    .await?;

    issued.ok_or_else(|| Refusal::invalid_grant(CODE_REVOKED).into())
}

/// `validateCodeChallenge()`: the verifier has to be the one the authorization request committed to.
/// One sent for a code without a challenge is refused too, as a downgrade attack (RFC 9700).
fn verify_challenge(code: &CodePayload, verifier: Option<String>) -> Result<(), Failure> {
    let Some(challenge) = &code.code_challenge else {
        return match verifier {
            Some(_) => Err(Refusal::invalid_request("code_verifier received when no code_challenge is present").into()),
            None => Ok(()),
        };
    };
    let verifier = verifier.ok_or_else(|| Refusal::invalid_parameter("code_verifier"))?;
    if !PKCE.is_match(&verifier) {
        return Err(Refusal::invalid_request("Code Verifier must follow the specifications of RFC-7636.").into());
    }

    let expected = match code.code_challenge_method.as_deref() {
        Some("S256") => URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes())),
        Some("plain") => verifier,
        method => {
            return Err(laravel::Error::msg(format!("Unsupported code challenge method {method:?}")).into());
        }
    };
    if !bool::from(expected.as_bytes().ct_eq(challenge.as_bytes())) {
        return Err(Refusal::invalid_grant("Failed to verify `code_verifier`.").into());
    }

    Ok(())
}

/// Swaps a refresh token for new tokens with the same scopes or fewer, revoking the old ones.
async fn refresh(parameters: &Parameters, client: &Client) -> Result<IssuedTokens, Failure> {
    let sealed = parameters.require("refresh_token")?;
    let payload = tokens::open(&sealed)
        .await?
        .and_then(|payload| serde_json::from_value::<RefreshPayload>(payload).ok());
    let Some(old) = payload else {
        return Err(Refusal::invalid_refresh_token("Cannot decrypt the refresh token").into());
    };

    if old.client_id != client.id {
        return Err(Refusal::invalid_refresh_token("Token is not linked to client").into());
    }
    if old.expire_time < laravel::now().timestamp().as_second() {
        return Err(Refusal::invalid_refresh_token("Token has expired").into());
    }
    if !is_unspent("oauth_refresh_tokens", &old.refresh_token_id).await? {
        return Err(Refusal::invalid_refresh_token(REFRESH_TOKEN_REVOKED).into());
    }
    let requested = parameters.get("scope")?.unwrap_or_else(|| old.scopes.join(" "));
    let scopes = known_scopes(&requested, None)?;
    if let Some(added) = scopes.iter().find(|scope| !old.scopes.contains(scope)) {
        return Err(Refusal::invalid_scope(added, None).into());
    }

    let scopes = without_wildcard(scopes);
    let issued = db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        if !spend("oauth_refresh_tokens", &old.refresh_token_id).await? {
            return Ok(None);
        }
        db::table("oauth_access_tokens")
            .filter(col("id").eq(old.access_token_id.as_str()))
            .update(values! { revoked: true, updated_at: laravel::now().timestamp() })
            .await?;

        tokens::issue(client, old.user_id.as_deref(), &scopes).await.map(Some)
    })
    .await?;

    issued.ok_or_else(|| Refusal::invalid_refresh_token(REFRESH_TOKEN_REVOKED).into())
}

/// `finalizeScopes()`: no user grants every scope at once.
fn without_wildcard(mut scopes: Vec<String>) -> Vec<String> {
    scopes.retain(|scope| scope != "*");
    scopes
}

async fn is_unspent(table: &'static str, id: &str) -> laravel::Result<bool> {
    db::table(table)
        .filter(col("id").eq(id) & col("revoked").eq(false))
        .exists()
        .await
}

/// Revokes a code or refresh token, unless another request already did.
async fn spend(table: &'static str, id: &str) -> laravel::Result<bool> {
    let spent = db::table(table)
        .filter(col("id").eq(id) & col("revoked").eq(false))
        .update(values! { revoked: true })
        .await?;

    Ok(spent > 0)
}
