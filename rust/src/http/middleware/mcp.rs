//! What guards the MCP endpoints: laravel/mcp's checks of the origin and of the headers that repeat
//! the message, then the token (`auth:sanctum` and `abilities:mcp:read` on `/mcp`, `auth:api` and
//! `CheckToken:mcp:use` on `/mcp/oauth`) and `throttle:mcp`.

use laravel::axum::body::{Body, to_bytes};
use laravel::http::{Next, middleware};
use laravel::prelude::*;
use serde_json::{Value, json};

use super::api_v1::{MAX_JSON_BODY, personal_access_token, throttled};
use crate::config::accounts::Accounts;
use crate::enums::OAuthScope;
use crate::http::handlers::mcp::{RawMessage, WriteAccess};
use crate::http::handlers::oauth::discovery;
use crate::http::{app_url, auth_entry_point, current_user};
use crate::mcp::header_value::{self, HeaderValue};
use crate::mcp::message::{
    self, Call, HANDSHAKE_VERSIONS, HEADER_MISMATCH, INVALID_PARAMS, INVALID_REQUEST, PROTOCOL_VERSION, RpcError,
    SUPPORTED_VERSIONS, UNSUPPORTED_PROTOCOL_VERSION,
};
use crate::models::User;
use crate::services::oauth::access_token::AccessToken;
use crate::services::oauth::transient_token;
use crate::support::json_encoding;
use crate::support::url_parts::UrlParts;

const VERSION_HEADER: &str = "MCP-Protocol-Version";
const METHOD_HEADER: &str = "Mcp-Method";
const NAME_HEADER: &str = "Mcp-Name";

/// `ValidateOrigin`: a browser page may only call the server from the app itself or from the user's
/// own machine, so no other site reaches it through the user's browser. An assistant sends no
/// `Origin`.
#[middleware]
pub async fn validate_mcp_origin(request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(origin) = request.headers().get("origin")
        && !is_allowed_origin(origin.to_str().unwrap_or_default()).await?
    {
        let refusal = RpcError::new(None, INVALID_REQUEST, "Forbidden: The request origin is not allowed.");

        return Ok(refused(StatusCode::FORBIDDEN, &refusal.body));
    }

    Ok(next.run(request).await)
}

async fn is_allowed_origin(origin: &str) -> laravel::Result<bool> {
    let Some(origin) = normalized_origin(origin) else {
        return Ok(false);
    };
    let is_local = UrlParts::parse(&origin)
        .and_then(|url| url.host)
        .is_some_and(|host| ["localhost", "127.0.0.1", "[::1]"].contains(&host));

    Ok(is_local || normalized_origin(&app_url("").await?).is_some_and(|app| app == origin))
}

/// An origin without its default port, or nothing when it is no `http` one.
fn normalized_origin(origin: &str) -> Option<String> {
    let origin = origin.trim().to_ascii_lowercase();
    let url = UrlParts::parse(&origin)?;
    let (scheme, host) = (url.scheme?, url.host?);
    let default_port = match scheme {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let port = url
        .port
        .filter(|port| *port != default_port)
        .map(|port| format!(":{port}"))
        .unwrap_or_default();

    Some(format!("{scheme}://{host}{port}"))
}

/// `ValidateMcpHeaders`: since 2026-07-28 a message repeats its version, its method and what it acts
/// on in headers, which must match it. Hands the message on to the server in [`RawMessage`] and takes
/// it off the request, whose body the framework would refuse itself when it isn't JSON.
#[middleware]
pub async fn validate_mcp_headers(request: Request, next: Next) -> laravel::Result<Response> {
    let (mut parts, body) = request.into_http().into_parts();
    let raw = to_bytes(body, MAX_JSON_BODY)
        .await
        .map_err(|error| laravel::Error::new(StatusCode::PAYLOAD_TOO_LARGE, error))?;
    let header = |name: &str| parts.headers.get(name).map(|value| value.as_bytes().to_vec());

    if let Some(refusal) = header_refusal(&raw, header) {
        return Ok(refused(StatusCode::BAD_REQUEST, &refusal));
    }

    parts.headers.remove("content-length");
    let mut request = Request::from_http(laravel::axum::http::Request::from_parts(parts, Body::empty()));
    request.extensions_mut().insert(RawMessage(raw));

    Ok(next.run(request).await)
}

fn header_refusal(raw: &[u8], header: impl Fn(&str) -> Option<Vec<u8>>) -> Option<Value> {
    let Value::Object(mut body) = message::decode(raw)? else {
        return None;
    };
    let id = body.remove("id").filter(|id| !id.is_null())?;
    let method = body.get("method")?.as_str()?.to_owned();
    let params = match body.remove("params") {
        Some(Value::Object(params)) => params,
        _ => serde_json::Map::new(),
    };
    let call = Call { id, method, params };

    let refusal = if call.is_legacy() {
        unsupported_handshake(&call, header(VERSION_HEADER)?)
    } else {
        let version = call.meta().and_then(|meta| meta.get(PROTOCOL_VERSION));
        let name_key = call.name_key();
        let name = name_key.and_then(|key| call.params.get(key));

        mismatch(
            VERSION_HEADER,
            header(VERSION_HEADER),
            version.and_then(Value::as_str),
            true,
        )
        .or_else(|| mismatch(METHOD_HEADER, header(METHOD_HEADER), Some(&call.method), true))
        .or_else(|| {
            mismatch(
                NAME_HEADER,
                header(NAME_HEADER),
                name.and_then(Value::as_str),
                name_key.is_some(),
            )
        })
        .map(|message| call.error(HEADER_MISMATCH, message))
    };

    refusal.map(|refusal| refusal.body)
}

/// Why a message that names no version can't be of the one its header says.
fn unsupported_handshake(call: &Call, version: Vec<u8>) -> Option<RpcError> {
    let is = |known: &&str| version == known.as_bytes();
    if version.is_empty() || HANDSHAKE_VERSIONS.iter().any(is) {
        return None;
    }
    if SUPPORTED_VERSIONS.iter().any(is) {
        return Some(call.error(
            INVALID_PARAMS,
            format!("Invalid params: The request [_meta] is missing the required [{PROTOCOL_VERSION}] member."),
        ));
    }

    let requested = HeaderValue::new(&version).printable();

    Some(
        call.error(UNSUPPORTED_PROTOCOL_VERSION, "Unsupported protocol version")
            .with_data(json!({ "supported": HANDSHAKE_VERSIONS, "requested": requested })),
    )
}

fn mismatch(name: &str, header: Option<Vec<u8>>, expected: Option<&str>, required: bool) -> Option<String> {
    let header = header.unwrap_or_default();
    let value = header.trim_ascii();
    if value.is_empty() {
        return required.then(|| format!("Header mismatch: The [{name}] header is required."));
    }
    if !header_value::is_safe(value) {
        return Some(format!(
            "Header mismatch: The [{name}] header value contains invalid characters."
        ));
    }

    let value = if name == NAME_HEADER {
        HeaderValue::from_header(value)
    } else {
        HeaderValue::new(value)
    };
    let expected = expected.filter(|expected| !value.matches(expected))?;

    Some(format!(
        "Header mismatch: The [{name}] header value [{}] does not match the request body value [{expected}].",
        value.printable()
    ))
}

/// `response()->json()` of a refusal.
fn refused(status: StatusCode, body: &Value) -> Response {
    (status, json_encoding::encode(body))
        .into_response()
        .with_header("content-type", "application/json")
}

/// Lets a request through as the user of its personal access token, which must carry `mcp:read`: an
/// API token gets a `403`.
// @parity middleware:alias:abilities
#[middleware]
pub async fn authenticate_mcp_token(mut request: Request, next: Next) -> laravel::Result<Response> {
    let token = match request.bearer_token() {
        Some(bearer) => personal_access_token(bearer).await?,
        None => None,
    };
    let Some((mut token, user)) = token else {
        return unauthenticated(&request).await;
    };
    token.touch_last_used().await?;
    if !token.can("mcp:read") {
        let body = json!({ "message": "Invalid ability provided." });

        return Ok((StatusCode::FORBIDDEN, Json(body)).into_response());
    }

    request.extensions_mut().insert(WriteAccess(token.can("mcp:write")));
    request.extensions_mut().insert::<User>(user);

    Ok(next.run(request).await)
}

/// Lets a request through as the user of its OAuth access token, which must carry `mcp:use`: an API
/// app's token gets a `403`. Without a bearer token, the `laravel_token` cookie stands for its user,
/// with every scope. Without a valid one of either, a `401` names the metadata the client finds the
/// authorization server with, which is how Claude and ChatGPT start signing in.
#[middleware]
pub async fn authenticate_mcp_oauth(mut request: Request, next: Next) -> laravel::Result<Response> {
    // The user agrees to changes on the consent screen.
    request.extensions_mut().insert(WriteAccess(true));
    let token = match request.bearer_token() {
        Some(bearer) => AccessToken::authenticate(bearer).await?,
        None => {
            let Some(user) = transient_token::authenticate(&request).await? else {
                return unauthenticated(&request).await;
            };
            request.extensions_mut().insert::<User>(user);

            return Ok(next.run(request).await);
        }
    };
    let Some(token) = token else {
        return unauthenticated(&request).await;
    };
    if !token.can(OAuthScope::Mcp) {
        let body = json!({ "message": "Invalid scope(s) provided." });

        return Ok((StatusCode::FORBIDDEN, Json(body)).into_response());
    }

    request.extensions_mut().insert::<User>(token.user);

    Ok(next.run(request).await)
}

/// A client that doesn't take JSON is sent to sign in, as any guest is. laravel/mcp puts JSON first
/// among the types the client accepts (`ReorderJsonAccept`), so anywhere in the list will do.
async fn unauthenticated(request: &Request) -> laravel::Result<Response> {
    let takes_json = request
        .header("accept")
        .is_some_and(|accept| accept.contains("application/json"));
    if !takes_json && !request.expects_json() {
        return Ok(Redirect::to(auth_entry_point::guest_redirect(request).await?).into_response());
    }

    let metadata = discovery::protected_resource_url(request, request.path().trim_end_matches('/'));
    let challenge = format!(r#"Bearer realm="mcp", resource_metadata="{metadata}""#);
    let body = json!({ "message": "Unauthenticated." });

    Ok((StatusCode::UNAUTHORIZED, Json(body))
        .into_response()
        .with_header("www-authenticate", challenge))
}

/// `throttle:mcp`: 60 requests a minute per user, 600 for the shared demo and press accounts, which
/// several people drive at once.
#[middleware]
pub async fn throttle_mcp(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(user) = current_user(&request).await? else {
        return unauthenticated(&request).await;
    };
    let limit = if user.is_restricted_shared_account(&Accounts::current().await?) {
        600
    } else {
        60
    };

    throttled(&format!("mcp:{}", user.id), limit, request, next).await
}
