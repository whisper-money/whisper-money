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
/// ID.
///
/// # Errors
///
/// Fails when the client can't be written, or before that when a redirect URI isn't allowed: the
/// request's own checks explain it to the client, and this one can't be skipped.
pub async fn register(name: Option<&str>, redirect_uris: &Value) -> laravel::Result<String> {
    let may_all_be_used = match redirect_uris {
        Value::Array(uris) => uris.iter().all(may_be_used),
        Value::Object(uris) => uris.values().all(may_be_used),
        _ => false,
    };
    if !may_all_be_used {
        return Err(laravel::Error::msg("An app asked for a redirect URI it may not use"));
    }

    let first = redirect_uris.get(0).or_else(|| redirect_uris.get("0"));
    let name = name
        .or_else(|| PhpUrl::parse(first?.as_str()?)?.host)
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

fn may_be_used(uri: &Value) -> bool {
    uri.as_str()
        .is_some_and(|uri| !leads_off_the_allowlist(uri) && is_allowed_redirect_uri(uri).is_ok())
}

/// The refusal of `RegisterController::isPermittedRedirectUri()`: a web address must name, with no
/// credentials, a host of the allowlist on its default port, or this machine. Read from its parts,
/// as a prefix such as `http://127.0.0.1:` also starts `http://127.0.0.1:x@evil.test`.
#[must_use]
pub fn leads_off_the_allowlist(uri: &str) -> bool {
    let Some(parts) = PhpUrl::parse(uri).filter(|parts| parts.user.is_none()) else {
        return true;
    };

    match parts.scheme {
        Some("http") => !is_loopback(&parts),
        Some("https") => {
            parts.port.is_some()
                || parts
                    .host
                    .is_none_or(|host| !REDIRECT_HOSTS.contains(&host.to_ascii_lowercase().as_str()))
        }
        // Not a web address: `is_allowed_redirect_uri` refuses it.
        _ => false,
    }
}

/// laravel/mcp's own check, after [`leads_off_the_allowlist`]: a valid web address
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_is_the_one_php_reads() {
        let config = include_str!("../../../../config/mcp.php");
        let (_, list) = config.split_once("'redirect_domains' => [").expect("the list");
        let (list, _) = list.split_once("],").expect("its end");
        let domains: Vec<&str> = list
            .lines()
            .filter_map(|line| line.trim().strip_prefix('\'')?.strip_suffix("',"))
            .collect();

        let mut rust = REDIRECT_HOSTS.map(|host| format!("https://{host}")).to_vec();
        rust.push("http://localhost".to_owned());
        assert_eq!(domains, rust);
    }
}
