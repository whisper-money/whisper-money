//! How League's server words and sends its refusals (`OAuthServerException`): the JSON of RFC 6749,
//! or a redirect to the client carrying the same fields.

use laravel::http::header::{CONTENT_TYPE, HeaderValue, LOCATION, WWW_AUTHENTICATE};
use laravel::prelude::*;
use serde_json::{Map, Value};

use crate::mail::markdown;
use crate::support::json_encoding;
use crate::support::strings::urlencode;

/// A request the OAuth server refuses. It is an answer, not a failure, so it is never reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    error: &'static str,
    description: String,
    hint: Option<String>,
    status: StatusCode,
    redirect: Option<String>,
    state: Option<String>,
}

/// Why an OAuth request got no answer: the server refused it, or something broke.
#[derive(Debug)]
pub enum Failure {
    Refused(Refusal),
    Broken(laravel::Error),
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<laravel::Error> for Failure {
    fn from(error: laravel::Error) -> Self {
        Self::Broken(error)
    }
}

impl Failure {
    /// The refusal as a response to a request with this `Authorization` header.
    ///
    /// # Errors
    ///
    /// Fails with what broke.
    pub fn into_response(self, authorization: Option<&str>) -> laravel::Result<Response> {
        match self {
            Self::Refused(refusal) => refusal.into_response(authorization),
            Self::Broken(error) => Err(error),
        }
    }
}

impl Refusal {
    fn new(error: &'static str, status: StatusCode, description: &str) -> Self {
        Self {
            error,
            description: description.to_owned(),
            hint: None,
            status,
            redirect: None,
            state: None,
        }
    }

    fn hinting(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn redirecting(mut self, to: impl Into<String>) -> Self {
        self.redirect = Some(to.into());
        self
    }

    #[must_use]
    pub fn unsupported_grant_type() -> Self {
        Self::new(
            "unsupported_grant_type",
            StatusCode::BAD_REQUEST,
            "The authorization grant type is not supported by the authorization server.",
        )
        .hinting("Check that all required parameters have been provided")
    }

    #[must_use]
    pub fn invalid_parameter(name: &str) -> Self {
        Self::invalid_request(format!("Check the `{name}` parameter"))
    }

    #[must_use]
    pub fn invalid_request(hint: impl Into<String>) -> Self {
        Self::new(
            "invalid_request",
            StatusCode::BAD_REQUEST,
            "The request is missing a required parameter, includes an invalid parameter value, includes a parameter \
             more than once, or is otherwise malformed.",
        )
        .hinting(hint)
    }

    #[must_use]
    pub fn invalid_client() -> Self {
        Self::new(
            "invalid_client",
            StatusCode::UNAUTHORIZED,
            "Client authentication failed",
        )
    }

    #[must_use]
    pub fn unauthorized_client() -> Self {
        Self::new(
            "unauthorized_client",
            StatusCode::BAD_REQUEST,
            "The authenticated client is not authorized to use this authorization grant type.",
        )
    }

    /// An unknown scope, sent back to the client when `redirect` is where it can be told.
    #[must_use]
    pub fn invalid_scope(scope: &str, redirect: Option<String>) -> Self {
        let scope = markdown::escape(scope);
        let refusal = Self::new(
            "invalid_scope",
            StatusCode::BAD_REQUEST,
            "The requested scope is invalid, unknown, or malformed",
        )
        .hinting(format!("Check the `{scope}` scope"));

        Self { redirect, ..refusal }
    }

    #[must_use]
    pub fn invalid_grant(hint: &str) -> Self {
        Self::new(
            "invalid_grant",
            StatusCode::BAD_REQUEST,
            "The provided authorization grant (e.g., authorization code, resource owner credentials) or refresh token \
             is invalid, expired, revoked, does not match the redirection URI used in the authorization request, or \
             was issued to another client.",
        )
        .hinting(hint)
    }

    #[must_use]
    pub fn invalid_refresh_token(hint: &str) -> Self {
        Self::new(
            "invalid_grant",
            StatusCode::BAD_REQUEST,
            "The refresh token is invalid.",
        )
        .hinting(hint)
    }

    #[must_use]
    pub fn denied_by_the_user(redirect: String) -> Self {
        Self::new(
            "access_denied",
            StatusCode::UNAUTHORIZED,
            "The resource owner or authorization server denied the request.",
        )
        .hinting("The user denied the request")
        .redirecting(redirect)
    }

    /// `GuardsOAuthScopes::failAuthorization()`.
    #[must_use]
    pub fn of_the_scopes(error: &'static str, description: &str, redirect: String) -> Self {
        Self::new(error, StatusCode::BAD_REQUEST, description).redirecting(redirect)
    }

    #[must_use]
    pub fn login_required(redirect: &str, state: Option<String>) -> Self {
        let refusal = Self::new(
            "login_required",
            StatusCode::UNAUTHORIZED,
            "The authorization server requires end-user authentication.",
        )
        .hinting("The user is not authenticated")
        .redirecting(redirect);

        Self { state, ..refusal }
    }

    #[must_use]
    pub fn consent_required(redirect: &str, state: Option<String>) -> Self {
        let refusal = Self::new(
            "consent_required",
            StatusCode::UNAUTHORIZED,
            "The authorization server requires end-user consent.",
        )
        .redirecting(redirect);

        Self { state, ..refusal }
    }

    /// `generateHttpResponse()`. A client that tried to authenticate with a header is told how to.
    fn into_response(self, authorization: Option<&str>) -> laravel::Result<Response> {
        let fields = [
            ("state", self.state),
            ("error", Some(self.error.to_owned())),
            ("error_description", Some(self.description)),
            ("hint", self.hint),
        ];
        let fields: Vec<(&str, String)> = fields
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?)))
            .collect();

        if let Some(redirect) = self.redirect {
            let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();

            return found(&with_query(&redirect, &fields));
        }

        let body: Map<String, Value> = fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), Value::from(value)))
            .collect();
        let mut response = (self.status, json_encoding::encode(&Value::Object(body))).into_response();
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if let Some(authorization) = authorization.filter(|header| self.error == "invalid_client" && !header.is_empty())
        {
            let challenge = if authorization.starts_with("Bearer") {
                r#"Bearer realm="OAuth""#
            } else {
                r#"Basic realm="OAuth""#
            };
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static(challenge));
        }

        Ok(response)
    }
}

/// `uri` with these parameters added to its query string, as `http_build_query()` writes them.
#[must_use]
pub fn with_query(uri: &str, fields: &[(&str, &str)]) -> String {
    let query: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", urlencode(value)))
        .collect();
    let separator = if uri.contains('?') { '&' } else { '?' };

    format!("{uri}{separator}{}", query.join("&"))
}

/// A `302` to a client's redirect URI, kept to the byte: it isn't always one of `http`.
///
/// # Errors
///
/// Fails when the URI can't be sent in a header.
pub fn found(location: &str) -> laravel::Result<Response> {
    let location =
        HeaderValue::from_bytes(location.as_bytes()).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let mut response = StatusCode::FOUND.into_response();
    response.headers_mut().insert(LOCATION, location);

    Ok(response)
}
