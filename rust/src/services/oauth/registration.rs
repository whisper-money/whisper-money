//! Registering an app, and where one may ask to have its codes sent.

use laravel::db::{self, values};
use serde_json::{Value, json};

use crate::rules::is_url;
use crate::support::ordered_uuid::ordered_uuid7;
use crate::support::php_json;
use crate::support::php_url::PhpUrl;

/// `mcp.redirect_domains`, all `https`. Its `http://localhost` stands for the apps on the user's own
/// machine, on any port: [`is_loopback`].
// @parity config:mcp.redirect_domains
const REDIRECT_HOSTS: [&str; 4] = [
    "claude.ai",
    "chatgpt.com",
    "www.perplexity.ai",
    "enterprise.perplexity.ai",
];
const LOOPBACK_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

pub const GRANT_TYPES: [&str; 2] = ["authorization_code", "refresh_token"];

/// Registers a public client, named after where it redirects when it gives no name, and returns its
/// ID. Its redirect URIs have passed [`is_permitted_redirect_uri`] and [`is_allowed_redirect_uri`].
///
/// # Errors
///
/// Fails when the client can't be written.
pub async fn register(name: Option<&str>, redirect_uris: &Value) -> laravel::Result<String> {
    let name = name
        .or_else(|| PhpUrl::parse(redirect_uris.get(0)?.as_str()?)?.host)
        .unwrap_or("MCP Client");
    let id = ordered_uuid7().to_string();
    let now = laravel::now().timestamp();
    db::table("oauth_clients")
        .insert(values! {
            id: id.as_str(),
            name: name,
            redirect_uris: php_json::encode(redirect_uris),
            grant_types: json!(GRANT_TYPES).to_string(),
            revoked: false,
            created_at: now,
            updated_at: now,
        })
        .await?;

    Ok(id)
}

/// `RegisterController::isPermittedRedirectUri()`: whether a web address names, with no credentials,
/// a host of the allowlist on its default port, or this machine. Read from its parts, as a prefix
/// such as `http://127.0.0.1:` also starts `http://127.0.0.1:x@evil.test`.
#[must_use]
pub fn is_permitted_redirect_uri(uri: &str) -> bool {
    let Some(parts) = PhpUrl::parse(uri).filter(|parts| parts.user.is_none()) else {
        return false;
    };

    match parts.scheme {
        Some("http") => is_loopback(&parts),
        Some("https") => {
            parts.port.is_none()
                && parts
                    .host
                    .is_some_and(|host| REDIRECT_HOSTS.contains(&host.to_ascii_lowercase().as_str()))
        }
        // Left to `is_allowed_redirect_uri`.
        _ => true,
    }
}

/// laravel/mcp's own check, of a URI [`is_permitted_redirect_uri`] let through: a valid web address
/// that starts as the allowlist writes it. No custom scheme is allowed (`mcp.custom_schemes`).
///
/// # Errors
///
/// Says what is wrong with the URI.
pub fn is_allowed_redirect_uri(uri: &str) -> Result<(), &'static str> {
    let parts = PhpUrl::parse(uri).unwrap_or_default();
    if !matches!(parts.scheme, Some("http" | "https")) || !is_url(uri) {
        return Err("is not a valid URL.");
    }

    let is_listed = REDIRECT_HOSTS
        .iter()
        .any(|host| uri.starts_with(&format!("https://{host}/")));
    if is_listed || is_loopback(&parts) {
        Ok(())
    } else {
        Err("is not a permitted redirect domain.")
    }
}

fn is_loopback(parts: &PhpUrl<'_>) -> bool {
    parts.scheme == Some("http")
        && parts.user.is_none()
        && parts
            .host
            .is_some_and(|host| LOOPBACK_HOSTS.contains(&host.to_ascii_lowercase().as_str()))
}
