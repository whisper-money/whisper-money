//! The `api-v1` middleware group (`bootstrap/app.php`): the per-IP throttle caps anonymous floods
//! before any token lookup, then the bearer token authenticates the caller, so the usage metric,
//! the per-user throttle, the plan gate and the per-user idempotency cache all know who it is.

use laravel::auth::{Authenticate, RequestGuard};
use laravel::axum::body::Body;
use laravel::axum::body::to_bytes;
use laravel::cache;
use laravel::container::singleton;
use laravel::http::{HeaderValue, Method, Next, middleware};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::config::accounts::Accounts;
use crate::config::cors::EXPOSED_HEADERS_AS_CONFIGURED;
use crate::enums::{ApiCredential, OAuthScope};
use crate::http::api_v1::{ApiV1Error, TOO_MANY_ATTEMPTS};
use crate::http::current_user;
use crate::models::{ApiRequest, PersonalAccessToken, User};
use crate::services::oauth::access_token::AccessToken;
use crate::services::oauth::transient_token;
use crate::support;
use crate::support::rate_limiter::{self, Hit};

const READ_ABILITY: &str = "api:read";
const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);
const WRITE_ABILITY: &str = "api:write";

/// What authenticated the request: the user, and the credential for the usage metric.
#[derive(Clone)]
pub struct ApiCaller {
    pub user: User,
    pub credential: ApiCredential,
    pub oauth_client_id: Option<String>,
}

/// The request guard of the `/api/v1` routes: the caller [`authenticate_api_request`] found.
#[singleton]
pub struct ApiTokens;

impl RequestGuard for ApiTokens {
    type User = User;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<User>> {
        Ok(request.extension::<ApiCaller>().map(|caller| caller.user.clone()))
    }
}

/// `ThrottleApiRequestsByIp` (the `api-v1-ip` limiter): 120 requests a minute per IP address,
/// counted before authentication so a flood of bogus tokens is capped too. It only answers a `429`
/// with `Retry-After`, leaving the `X-RateLimit-*` headers to the per-user budget.
#[middleware]
pub async fn throttle_api_requests_by_ip(request: Request, next: Next) -> laravel::Result<Response> {
    let key = format!("api-v1-ip:{}", request.ip());

    if let Hit::Throttled { retry_after, .. } = rate_limiter::attempt(&key, 120, MINUTE).await {
        return Err(too_many_attempts().with_header("retry-after", retry_after.to_string()));
    }

    Ok(next.run(request).await)
}

/// `AuthenticateApiRequest`: a bearer token, either a Sanctum personal access token carrying
/// `api:read`, plus `api:write` for any method but `GET`, `HEAD` and `OPTIONS`, or an OAuth access
/// token carrying `api:use`, which reads and writes. A session never authenticates here, nor does
/// the `laravel_token` cookie, nor an MCP or wildcard token.
#[middleware]
pub async fn authenticate_api_request(mut request: Request, next: Next) -> laravel::Result<Response> {
    let Some(caller) = caller(&request).await? else {
        return Err(ApiV1Error::unauthenticated("Unauthenticated."));
    };
    request.extensions_mut().insert(caller);

    Authenticate::via::<ApiTokens>().handle(request, next).await
}

/// Who the request's bearer token authenticates, once it may make the request.
async fn caller(request: &Request) -> laravel::Result<Option<ApiCaller>> {
    let Some(bearer) = request.bearer_token() else {
        return match transient_token::authenticate(request).await? {
            Some(_) => Err(ApiV1Error::unauthenticated("Authenticate with a bearer token.")),
            None => Ok(None),
        };
    };

    if let Some((mut token, user)) = personal_access_token(bearer).await? {
        token.touch_last_used().await?;
        authorize_personal_access_token(request.method(), &token)?;

        return Ok(Some(ApiCaller {
            user,
            credential: ApiCredential::PersonalAccessToken,
            oauth_client_id: None,
        }));
    }

    let Some(token) = AccessToken::authenticate(bearer).await? else {
        return Ok(None);
    };
    if !token.has_scope(OAuthScope::Api) || token.has_scope(OAuthScope::Mcp) {
        return Err(ApiV1Error::insufficient_scope(
            "This access token was not granted the api:use scope.",
        ));
    }

    Ok(Some(ApiCaller {
        user: token.user,
        credential: ApiCredential::OAuth,
        oauth_client_id: Some(token.client_id),
    }))
}

/// The live personal access token the bearer names, with its owner.
pub(super) async fn personal_access_token(bearer: &str) -> laravel::Result<Option<(PersonalAccessToken, User)>> {
    let Some(token) = PersonalAccessToken::find_token(bearer)
        .await?
        .filter(|token| !token.is_expired())
    else {
        return Ok(None);
    };

    Ok(token.owner().await?.map(|user| (token, user)))
}

/// The personal-token ability a request with this method needs.
#[must_use]
pub fn required_ability(method: &Method) -> &'static str {
    if [Method::GET, Method::HEAD, Method::OPTIONS].contains(method) {
        READ_ABILITY
    } else {
        WRITE_ABILITY
    }
}

fn authorize_personal_access_token(method: &Method, token: &PersonalAccessToken) -> laravel::Result<()> {
    if !token.has_ability(READ_ABILITY) {
        return Err(ApiV1Error::insufficient_scope(
            "This token cannot be used with the API. Create an API token in Settings → API.",
        ));
    }

    if required_ability(method) == WRITE_ABILITY && !token.has_ability(WRITE_ABILITY) {
        return Err(ApiV1Error::insufficient_scope(
            "This token is read-only. Create a read & write token to make changes.",
        ));
    }

    Ok(())
}

/// `RecordApiRequest`: one `api_requests` row per authenticated request, whatever its outcome, so
/// the gate's `403`s and the throttle's `429`s show up too. A failed insert is reported, never
/// breaking a working request.
#[middleware]
pub async fn record_api_request(request: Request, next: Next) -> laravel::Result<Response> {
    let caller = request.extension::<ApiCaller>().cloned();
    let method = request.method().to_string();
    let endpoint = request
        .current_route()
        .map(|route| crate::routes::api_v1::endpoint(request.method(), route.uri()))
        .unwrap_or_default();

    let response = next.run(request).await;

    if let Some(caller) = caller {
        let recorded = create!(ApiRequest {
            user_id: caller.user.id,
            method: method,
            endpoint: endpoint,
            credential: caller.credential,
            oauth_client_id: caller.oauth_client_id,
            status: response.status().as_u16(),
        })
        .await;

        if let Err(error) = recorded {
            laravel::report(error);
        }
    }

    Ok(response)
}

/// `throttle:api-v1`: 60 requests a minute per user, answered with `X-RateLimit-Limit` and
/// `X-RateLimit-Remaining`, plus `Retry-After` and `X-RateLimit-Reset` once exhausted, counted in PHP's
/// fixed window.
#[middleware]
pub async fn throttle_api_v1(request: Request, next: Next) -> laravel::Result<Response> {
    const LIMIT: u64 = 60;
    let Some(user) = current_user(&request).await? else {
        return Err(ApiV1Error::unauthenticated("Unauthenticated."));
    };
    let key = format!("api-v1:{}", user.id);

    throttled(&key, LIMIT, request, next).await
}

/// The `throttle:60,1` of the OpenAPI spec and the `throttle` of `/oauth/token`, which share their
/// count: 60 requests a minute per IP address, keyed as Laravel keys
/// an unnamed limit for a guest (`sha1("{domain}|{ip}")`, the route having no domain), counted in
/// PHP's fixed window as [`throttle_api_v1`] is.
#[middleware]
pub async fn throttle_by_ip(request: Request, next: Next) -> laravel::Result<Response> {
    const LIMIT: u64 = 60;
    let key = hex::encode(Sha1::digest(format!("|{}", request.ip()).as_bytes()));

    throttled(&key, LIMIT, request, next).await
}

/// A `throttle` of `limit` requests a minute on `key`, in PHP's fixed window: `X-RateLimit-Limit`
/// and `X-RateLimit-Remaining` on the answer, plus `Retry-After` and `X-RateLimit-Reset` once
/// exhausted.
pub(super) async fn throttled(key: &str, limit: u64, request: Request, next: Next) -> laravel::Result<Response> {
    match rate_limiter::attempt(key, limit, MINUTE).await {
        Hit::Throttled { retry_after, reset_at } => Err(too_many_attempts()
            .with_header("x-ratelimit-limit", limit.to_string())
            .with_header("x-ratelimit-remaining", "0")
            .with_header("retry-after", retry_after.to_string())
            .with_header("x-ratelimit-reset", reset_at.to_string())),
        Hit::Allowed { remaining } => Ok(next
            .run(request)
            .await
            .with_header("x-ratelimit-limit", limit.to_string())
            .with_header("x-ratelimit-remaining", remaining.to_string())),
    }
}

/// `ThrottleRequestsException`.
fn too_many_attempts() -> laravel::Error {
    ApiV1Error::new(StatusCode::TOO_MANY_REQUESTS, "too_many_requests", TOO_MANY_ATTEMPTS).into_error()
}

/// `EnsureApiAccess`: the plan gate. A lapsed plan gets a `403` with the subscribe link, without
/// revoking any token; the shared demo and press accounts are refused outright.
#[middleware]
pub async fn ensure_api_access(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(user) = current_user(&request).await? else {
        return Err(ApiV1Error::unauthenticated("Unauthenticated."));
    };

    if user.is_restricted_shared_account(&Accounts::current().await?) {
        return Err(ApiV1Error::new(
            StatusCode::FORBIDDEN,
            "shared_account",
            "The API is not available on a shared account.",
        )
        .into_error());
    }

    if !user.has_pro_plan().await? {
        return Err(ApiV1Error::new(
            StatusCode::FORBIDDEN,
            "plan_required",
            "A paid (Standard) plan is required to use the Whisper Money API.",
        )
        .with("subscribe_url", crate::http::app_url("/subscribe").await?)
        .into_error());
    }

    Ok(next.run(request).await)
}

/// A successful response kept for replay.
#[derive(Serialize, Deserialize)]
struct StoredResponse {
    fingerprint: String,
    status: u16,
    content_type: Option<String>,
    location: Option<String>,
    body: String,
}

/// `HandleIdempotencyKey`: an optional `Idempotency-Key` on a `POST`. The first successful
/// response for a (user, key) pair is kept for 24 hours and replayed verbatim with
/// `Idempotent-Replayed: true`; reusing the key for another request is a `422`, and a retry racing
/// the original still in flight a `409`.
///
/// Partial: PHP keeps the response `serialize()`d, so a key first used against one backend isn't
/// replayed by the other (the lock is shared).
#[middleware]
pub async fn handle_idempotency_key(mut request: Request, next: Next) -> laravel::Result<Response> {
    let Some(key) = request.header("idempotency-key").map(str::to_owned) else {
        return Ok(next.run(request).await);
    };
    if *request.method() != Method::POST {
        return Ok(next.run(request).await);
    }
    if key.is_empty() || key.len() > 255 {
        return Err(ApiV1Error::bad_request(
            "invalid_idempotency_key",
            "The Idempotency-Key header must be between 1 and 255 characters.",
        ));
    }

    request.load_input().await?;
    let user_id = current_user(&request)
        .await?
        .map(|user: User| user.id.to_string())
        .unwrap_or_default();
    let cache_key = format!("api-v1:idempotency:{user_id}:{}", support::sha256(key.as_bytes()));
    let mut signed = format!("{} {}\n", request.method(), request.uri()).into_bytes();
    signed.extend_from_slice(request.content().map(AsRef::as_ref).unwrap_or_default());
    let fingerprint = support::sha256(&signed);

    let lock_name = format!("{cache_key}:lock");
    let lock = cache::lock(&lock_name, 30.seconds())?;
    if !lock.acquire().await? {
        return Err(ApiV1Error::new(
            StatusCode::CONFLICT,
            "idempotency_conflict",
            "A request with this Idempotency-Key is still being processed.",
        )
        .into_error());
    }

    let outcome = replay_or_store(&cache_key, &fingerprint, request, next).await;
    // The response is final by now: a lock that won't release expires on its own.
    if let Err(error) = lock.release().await {
        laravel::report(error);
    }

    outcome
}

async fn replay_or_store(
    cache_key: &str,
    fingerprint: &str,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    // A value the other backend stored doesn't decode here and counts as none (`cache_store`). A
    // cache that can't be read at all already failed the lock above, so this never runs a write
    // twice because the cache is down.
    if let Some(stored) = cache::get::<StoredResponse>(cache_key).await.ok().flatten() {
        if stored.fingerprint != fingerprint {
            return Err(InvalidInput::new()
                .with(
                    "Idempotency-Key",
                    "This Idempotency-Key was already used with a different request.",
                )
                .into());
        }

        return Ok(replay(stored));
    }

    let response = next.run(request).await;
    if !response.status().is_success() {
        return Ok(response);
    }

    let (parts, body) = response.into_http().into_parts();
    let bytes = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let stored = StoredResponse {
        fingerprint: fingerprint.to_owned(),
        status: parts.status.as_u16(),
        content_type: header("content-type"),
        location: header("location"),
        body: String::from_utf8_lossy(&bytes).into_owned(),
    };
    cache::put(cache_key, &stored, 1.day()).await?;

    Ok(Response::from_http(laravel::axum::http::Response::from_parts(
        parts,
        Body::from(bytes),
    )))
}

fn replay(stored: StoredResponse) -> Response {
    let status = StatusCode::from_u16(stored.status).unwrap_or(StatusCode::OK);
    let mut response = (status, stored.body).into_response();
    let headers = response.headers_mut();
    headers.remove("content-type");
    for (name, value) in [("content-type", stored.content_type), ("location", stored.location)] {
        if let Some(value) = value.and_then(|value| value.parse().ok()) {
            headers.insert(name, value);
        }
    }
    headers.insert("idempotent-replayed", HeaderValue::from_static("true"));

    response
}

/// The resources whose routes take an id, which `routes/api-v1.php` constrains with `whereUuid`.
const UUID_ROUTES: &[&str] = &[
    "accounts",
    "transactions",
    "categories",
    "labels",
    "automation-rules",
    "budgets",
    "savings-goals",
];

/// An id that isn't a UUID matches none of PHP's routes, so it is a `404` before any of the
/// group's middleware runs: no throttling, no token check, no usage row. First in the group.
#[middleware]
pub async fn reject_malformed_api_ids(request: Request, next: Next) -> laravel::Result<Response> {
    let path = request.path().trim_matches('/').to_owned();
    if names_a_malformed_id(&path) {
        return Err(route_not_found(&path));
    }

    Ok(next.run(request).await)
}

/// `api/v1/<resource>/<id>[/...]` with an id `whereUuid` refuses.
fn names_a_malformed_id(path: &str) -> bool {
    let mut segments = path.split('/');
    let (Some("api"), Some("v1"), Some(resource), Some(id)) =
        (segments.next(), segments.next(), segments.next(), segments.next())
    else {
        return false;
    };

    UUID_ROUTES.contains(&resource) && crate::rules::laravel_uuid(id).is_none()
}

fn route_not_found(path: &str) -> laravel::Error {
    ApiV1Error::new(
        StatusCode::NOT_FOUND,
        "not_found",
        format!("The route {path} could not be found."),
    )
    .into_error()
}

/// PHP's default `post_max_size`.
pub(super) const MAX_JSON_BODY: usize = 8 * 1024 * 1024;

/// A JSON body as PHP's `(array) json_decode($content, true)` reads it, which is what
/// `$request->all()` sees: an object as sent, a list keyed by position, a scalar as field `0`, and
/// nothing at all for `null` or a body that isn't JSON. Before the idempotency key, which reads
/// the body and would refuse one that isn't JSON.
#[middleware]
pub async fn read_json_bodies_as_fields(request: Request, next: Next) -> laravel::Result<Response> {
    let is_json = request
        .header("content-type")
        .is_some_and(|kind| kind.contains("/json") || kind.contains("+json"));
    if !is_json {
        return Ok(next.run(request).await);
    }

    let (mut parts, body) = request.into_http().into_parts();
    let bytes = to_bytes(body, MAX_JSON_BODY)
        .await
        .map_err(|error| laravel::Error::new(StatusCode::PAYLOAD_TOO_LARGE, error))?;
    let body = match fields_of_non_object(&bytes) {
        None => bytes,
        Some(fields) => {
            let encoded = serde_json::to_vec(&fields).unwrap_or_default();
            parts.headers.insert("content-length", HeaderValue::from(encoded.len()));
            encoded.into()
        }
    };

    Ok(next
        .run(Request::from_http(laravel::axum::http::Request::from_parts(
            parts,
            Body::from(body),
        )))
        .await)
}

/// The fields of a JSON body that isn't an object, as PHP casts it to an array; `None` for an
/// object (or no body), which reads the same on both sides.
fn fields_of_non_object(bytes: &[u8]) -> Option<indexmap::IndexMap<String, serde_json::Value>> {
    if bytes.is_empty() || serde_json::from_slice::<indexmap::IndexMap<String, serde_json::Value>>(bytes).is_ok() {
        return None;
    }

    Some(match serde_json::from_slice::<serde_json::Value>(bytes) {
        Ok(serde_json::Value::Array(items)) => items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        Ok(serde_json::Value::Null) | Err(_) => indexmap::IndexMap::new(),
        Ok(scalar) => indexmap::IndexMap::from([("0".to_owned(), scalar)]),
    })
}

/// What the public API answers outside its routes as PHP answers it. A `405` lists the allowed
/// methods in its message and `Allow` header, spaced as Symfony writes them (`GET, HEAD`); the
/// router adds `Allow` (`GET,HEAD`) only after the error renderer ran. A CORS preflight is a `204`,
/// and `Access-Control-Expose-Headers` lists the names cased as `config/cors.php` writes them,
/// where the framework's CORS middleware answers `200` and lowercases them (`fruitcake/php-cors`).
/// An empty answer (`OPTIONS`) is `text/html`, as a bare Laravel response is. Global and first, so it sees the router's and the CORS middleware's response.
#[middleware]
pub async fn normalize_api_responses(request: Request, next: Next) -> Response {
    if !crate::http::api_v1::handles(&request) {
        return next.run(request).await;
    }

    let is_preflight =
        *request.method() == Method::OPTIONS && request.header("access-control-request-method").is_some();
    let method = request.method().to_string();
    let path = request.path().trim_matches('/').to_owned();
    let mut response = next.run(request).await;

    // The router answers another method, or a bare `OPTIONS`, on a path whose id PHP's
    // `whereUuid` refuses, where PHP matched no route at all.
    let answered_by_router = response.status() == StatusCode::METHOD_NOT_ALLOWED
        || (method == "OPTIONS" && !is_preflight && response.status() == StatusCode::OK);
    if answered_by_router && names_a_malformed_id(&path) {
        let mut headers = response.headers().clone();
        headers.remove("allow");
        let body = serde_json::json!({
            "message": format!("The route {path} could not be found."),
            "code": "not_found",
        });
        response = crate::http::api_v1::render(StatusCode::NOT_FOUND, body, &headers);
    } else if response.status() == StatusCode::METHOD_NOT_ALLOWED {
        response = method_not_allowed(response, &method, &path);
    }
    if response.headers().contains_key("access-control-expose-headers") {
        response.headers_mut().insert(
            "access-control-expose-headers",
            HeaderValue::from_static(EXPOSED_HEADERS_AS_CONFIGURED),
        );
    }
    if is_preflight && response.status() == StatusCode::OK {
        *response.status_mut() = StatusCode::NO_CONTENT;
    }
    if !response.headers().contains_key("content-type") {
        response
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("text/html; charset=UTF-8"));
    }

    response
}

fn method_not_allowed(response: Response, method: &str, path: &str) -> Response {
    let allowed = response
        .headers()
        .get("allow")
        .and_then(|allow| allow.to_str().ok())
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(", ");
    let body = serde_json::json!({
        "message": format!("The {method} method is not supported for route {path}. Supported methods: {allowed}."),
        "code": "method_not_allowed",
    });

    let mut rendered = crate::http::api_v1::render(StatusCode::METHOD_NOT_ALLOWED, body, response.headers());
    if let Ok(allowed) = HeaderValue::from_str(&allowed) {
        rendered.headers_mut().insert("allow", allowed);
    }

    rendered
}
