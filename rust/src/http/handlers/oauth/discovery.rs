//! The metadata an OAuth client reads to find the authorization server (RFC 9728, RFC 8414):
//! laravel/mcp's `Mcp::oauthRoutes()`, with the scopes of `App\Mcp\OAuthRegistrar`. Every URL is on
//! the host the request was made to, so a client that fetched them from the dedicated OAuth host
//! stays on it.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::oauth::OAuth;
use crate::enums::OAuthScope;

const PROTECTED_RESOURCE: &str = "/.well-known/oauth-protected-resource";

/// Where the metadata of the resource at `path` (such as `/mcp/oauth`) is, which a `401` points to.
#[must_use]
pub fn protected_resource_url(request: &Request, path: &str) -> String {
    format!("{}{PROTECTED_RESOURCE}{path}", request.origin())
}

// @parity route:GET /.well-known/oauth-protected-resource
pub async fn protected_resource(request: Request) -> laravel::Result<Json<Value>> {
    describe_resource(&request, "").await
}

// @parity route:GET /.well-known/oauth-protected-resource/{path}
pub async fn nested_protected_resource(Params(path): Params<String>, request: Request) -> laravel::Result<Json<Value>> {
    describe_resource(&request, path.trim_matches('/')).await
}

/// `/api/v1` advertises `api:use`, and everything else `mcp:use` alone, which is what the Claude and
/// ChatGPT connectors read and request.
async fn describe_resource(request: &Request, path: &str) -> laravel::Result<Json<Value>> {
    let origin = request.origin();
    let resource = if path.is_empty() {
        origin.clone()
    } else {
        format!("{origin}/{path}")
    };
    let scope = if path == "api/v1" || path.starts_with("api/v1/") {
        OAuthScope::Api
    } else {
        OAuthScope::Mcp
    };

    Ok(Json(json!({
        "resource": resource,
        "authorization_servers": [issuer(request).await?],
        "scopes_supported": [scope.value()],
    })))
}

// @parity route:GET /.well-known/oauth-authorization-server
// @parity route:GET /.well-known/oauth-authorization-server/{path}
pub async fn authorization_server(request: Request) -> laravel::Result<Json<Value>> {
    let origin = request.origin();

    Ok(Json(json!({
        "issuer": issuer(&request).await?,
        "authorization_endpoint": format!("{origin}/oauth/authorize"),
        "token_endpoint": format!("{origin}/oauth/token"),
        "registration_endpoint": format!("{origin}/oauth/register"),
        "response_types_supported": ["code"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": OAuthScope::ALL.map(OAuthScope::value),
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_basic", "client_secret_post"],
    })))
}

async fn issuer(request: &Request) -> laravel::Result<String> {
    Ok(OAuth::authorization_server().await?.unwrap_or_else(|| request.origin()))
}
