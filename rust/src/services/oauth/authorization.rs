//! The authorization request a client sends the user with, and what goes back to the client:
//! League's `AuthCodeGrant`, for its first half.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::clients::Client;
use super::parameters::Parameters;
use super::refusal::{Failure, Refusal, with_query};
use super::{known_scopes, tokens};
use crate::enums::OAuthScope;

/// The syntax of a PKCE verifier and challenge (RFC 7636).
pub(super) static PKCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9\-._~]{43,128}$").expect("a valid pattern"));

/// A valid request, kept in the session while the user decides.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthorizationRequest {
    pub client_id: String,
    /// As the client sent it: the token request has to repeat it.
    pub redirect_uri: Option<String>,
    /// Where the user goes back to: the redirect URI, or the client's only one.
    destination: String,
    state: Option<String>,
    pub scopes: Vec<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
}

impl AuthorizationRequest {
    /// `validateAuthorizationRequest()`, with the client that made the request.
    ///
    /// # Errors
    ///
    /// Refuses an invalid request, without redirecting anywhere until the redirect URI is known to
    /// be the client's.
    pub async fn validate(parameters: &Parameters) -> Result<(Self, Client), Failure> {
        if parameters.require("response_type")? != "code" {
            return Err(Refusal::unsupported_grant_type().into());
        }
        let Some(client_id) = parameters.get("client_id")? else {
            return Err(Refusal::unsupported_grant_type().into());
        };
        let client = Client::find_active(&client_id)
            .await?
            .ok_or_else(Refusal::invalid_client)?;
        if !client.supports("authorization_code") {
            return Err(Refusal::unauthorized_client().into());
        }

        let redirect_uri = parameters.get("redirect_uri")?;
        let destination = match (&redirect_uri, client.redirect_uris.as_slice()) {
            (Some(uri), _) if client.may_redirect_to(uri) => uri.clone(),
            (None, [only]) if !only.is_empty() => only.clone(),
            _ => return Err(Refusal::invalid_client().into()),
        };
        let state = parameters.get("state")?;
        let scopes = parameters
            .get("scope")?
            .unwrap_or_else(|| OAuthScope::Mcp.value().to_owned());
        let scopes = known_scopes(&scopes, Some(&with_state(&destination, state.as_deref())))?;
        let challenge = code_challenge(parameters, &client)?;
        let (code_challenge, code_challenge_method) = challenge.unzip();

        let request = Self {
            client_id: client.id.clone(),
            redirect_uri,
            destination,
            state,
            scopes,
            code_challenge,
            code_challenge_method,
        };

        Ok((request, client))
    }

    /// The surface the request is for.
    #[must_use]
    pub fn surface(&self) -> OAuthScope {
        OAuthScope::from_requested(&self.scopes)
    }

    /// Where the client gets the code of an approved request.
    ///
    /// # Errors
    ///
    /// Fails when the code can't be issued.
    pub async fn approved_by(&self, user_id: &str) -> laravel::Result<String> {
        let code = tokens::issue_code(self, user_id).await?;
        let mut fields = vec![("code", code.as_str())];
        fields.extend(self.state.as_deref().map(|state| ("state", state)));

        Ok(with_query(&self.destination, &fields))
    }

    #[must_use]
    pub fn denied(&self) -> Refusal {
        Refusal::denied_by_the_user(with_state(&self.destination, self.state.as_deref()))
    }

    #[must_use]
    pub fn login_required(&self) -> Refusal {
        Refusal::login_required(&self.destination, self.state.clone())
    }

    #[must_use]
    pub fn consent_required(&self) -> Refusal {
        Refusal::consent_required(&self.destination, self.state.clone())
    }

    /// `failAuthorization()`: the client told of an error of the app's own rules.
    #[must_use]
    pub fn failed(&self, error: &'static str, description: &str) -> Refusal {
        let redirect = match &self.state {
            Some(state) => with_state(&self.destination, Some(state)),
            None => self.destination.clone(),
        };

        Refusal::of_the_scopes(error, description, redirect)
    }
}

fn with_state(uri: &str, state: Option<&str>) -> String {
    let fields: Vec<(&str, &str)> = state.map(|state| ("state", state)).into_iter().collect();

    with_query(uri, &fields)
}

/// The PKCE challenge and its method, which only a client with a secret may leave out.
fn code_challenge(parameters: &Parameters, client: &Client) -> Result<Option<(String, String)>, Refusal> {
    let Some(challenge) = parameters.get("code_challenge")? else {
        if client.is_confidential() {
            return Ok(None);
        }
        return Err(Refusal::invalid_request(
            "Code challenge must be provided for public clients",
        ));
    };
    let method = parameters
        .get("code_challenge_method")?
        .unwrap_or_else(|| "plain".to_owned());
    if !matches!(method.as_str(), "S256" | "plain") {
        return Err(Refusal::invalid_request(
            "Code challenge method must be one of `S256`, `plain`",
        ));
    }
    if !PKCE.is_match(&challenge) {
        return Err(Refusal::invalid_request(
            "Code challenge must follow the specifications of RFC-7636.",
        ));
    }

    Ok(Some((challenge, method)))
}
