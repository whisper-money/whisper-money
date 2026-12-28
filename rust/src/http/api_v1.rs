//! The public API's errors: `App\Http\ApiV1\ApiV1Exception` and `ErrorRenderer`.

use std::fmt;

use laravel::errors::Errors;
use laravel::http::HeaderMap;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

/// An expected `/api/v1` failure with a machine-readable `code` and optional extra fields,
/// rendered like every other v1 error: `ApiV1Exception`.
#[derive(Debug)]
pub struct ApiV1Error {
    status: StatusCode,
    code: &'static str,
    message: String,
    extra: Map<String, Value>,
}

impl ApiV1Error {
    #[must_use]
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: Map::new(),
        }
    }

    /// A field merged into the error body, such as `subscribe_url`.
    #[must_use]
    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.extra.insert(key.to_owned(), value.into());
        self
    }

    /// `ApiV1Exception::unauthenticated()`: a `401` asking for a bearer token.
    pub fn unauthenticated(message: &str) -> laravel::Error {
        Self::new(StatusCode::UNAUTHORIZED, "unauthenticated", message)
            .into_error()
            .with_header("www-authenticate", "Bearer")
    }

    pub fn insufficient_scope(message: &str) -> laravel::Error {
        Self::new(StatusCode::FORBIDDEN, "insufficient_scope", message).into_error()
    }

    pub fn bad_request(code: &'static str, message: &str) -> laravel::Error {
        Self::new(StatusCode::BAD_REQUEST, code, message).into_error()
    }

    pub fn into_error(self) -> laravel::Error {
        laravel::Error::new(self.status, self)
    }
}

impl fmt::Display for ApiV1Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ApiV1Error {}

/// The message `ThrottleRequestsException` carries.
pub const TOO_MANY_ATTEMPTS: &str = "Too Many Attempts.";

/// Whether the request is to the public API, whose errors all share one shape.
#[must_use]
pub fn handles(request: &Request) -> bool {
    let path = request.path().trim_end_matches('/');

    path == "/api/v1" || path.starts_with("/api/v1/")
}

/// `ErrorRenderer`: every `/api/v1` error answers `{"message": "...", "code": "not_found"}` plus
/// the fields an [`ApiV1Error`] carries, keeping its headers. Validation errors keep the standard
/// `422` body.
pub fn register(errors: &mut Errors) {
    errors.respond(|response, error, request| {
        if !handles(request) {
            return response;
        }
        if let Some(invalid) = error.downcast_ref::<InvalidInput>() {
            return match listed_errors(invalid) {
                Some(body) => render(response.status(), body, response.headers()),
                None => response,
            };
        }

        let status = response.status();
        let body = body(error, status, message(error, request, status));

        render(status, body, response.headers())
    });
}

/// The body [`register`] gives `error` on a matched route: what the widget gateway answers for an
/// endpoint it reads in process, without a request of its own.
#[must_use]
pub fn routed_error_body(error: &laravel::Error) -> Value {
    let status = error.status();

    body(error, status, routed_message(error, status))
}

fn body(error: &laravel::Error, status: StatusCode, message: String) -> Value {
    let mut body = json!({
        "message": message,
        "code": error
            .downcast_ref::<ApiV1Error>()
            .map_or_else(|| snake(&reason(status)), |error| error.code.to_owned()),
    });
    if let (Some(error), Some(body)) = (error.downcast_ref::<ApiV1Error>(), body.as_object_mut()) {
        body.extend(error.extra.clone());
    }

    body
}

/// The `422` body when the failing fields are `0`, `1`… in order, as a JSON list's items are
/// (`read_json_bodies_as_fields`): PHP's `json_encode` writes such an `errors` array as a list.
fn listed_errors(invalid: &InvalidInput) -> Option<serde_json::Value> {
    let errors = invalid.errors();
    let listed = errors
        .keys()
        .enumerate()
        .all(|(index, field)| *field == index.to_string());
    if errors.is_empty() || !listed {
        return None;
    }

    let total: usize = errors.values().map(Vec::len).sum();
    let first = errors.values().flatten().next().cloned().unwrap_or_default();
    let message = match total - 1 {
        0 => first,
        1 => format!("{first} (and 1 more error)"),
        more => format!("{first} (and {more} more errors)"),
    };

    Some(json!({ "message": message, "errors": errors.values().collect::<Vec<_>>() }))
}

/// An error body with the headers of the response it replaces, but its own content type.
pub fn render(status: StatusCode, body: serde_json::Value, headers: &HeaderMap) -> Response {
    let mut rendered = (status, Json(body)).into_response();
    for (name, value) in headers {
        if name != "content-type" && name != "content-length" {
            rendered.headers_mut().append(name.clone(), value.clone());
        }
    }

    rendered
}

/// Server errors never leak their message, a missing model gets the generic text where Laravel
/// names its class, and a missing route is worded as Symfony words it. (A `405` is worded once the
/// router has added its `Allow` header, by `normalize_api_responses`.)
fn message(error: &laravel::Error, request: &Request, status: StatusCode) -> String {
    if status == StatusCode::NOT_FOUND && error.downcast_ref::<ApiV1Error>().is_none() && !is_routed(request) {
        return format!(
            "The route {} could not be found.",
            request.path().trim_start_matches('/')
        );
    }

    routed_message(error, status)
}

fn routed_message(error: &laravel::Error, status: StatusCode) -> String {
    if let Some(error) = error.downcast_ref::<ApiV1Error>() {
        return error.message.clone();
    }

    match status.as_u16() {
        500.. | 404 | 403 | 401 => reason(status),
        429 => TOO_MANY_ATTEMPTS.to_owned(),
        _ => error.to_string(),
    }
}

fn is_routed(request: &Request) -> bool {
    request
        .current_route()
        .is_some_and(|route| !route.uri().ends_with("{fallback}"))
}

/// Symfony's reason phrase for a status (`Response::$statusTexts`), which words a few statuses
/// differently from the `http` crate.
#[must_use]
pub fn reason(status: StatusCode) -> String {
    match status.as_u16() {
        413 => "Content Too Large".to_owned(),
        422 => "Unprocessable Content".to_owned(),
        _ => status.canonical_reason().unwrap_or("Error").to_owned(),
    }
}

/// `Str::snake` of a reason phrase: `Too Many Requests` is `too_many_requests`.
fn snake(reason: &str) -> String {
    reason
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("_")
}
