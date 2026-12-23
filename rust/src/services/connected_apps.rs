//! `App\Services\ConnectedApps`: the OAuth apps a user has connected to one surface (MCP or API),
//! every client holding a live access token with that surface's scope. Settings → AI Connector
//! lists `mcp:use` apps and Settings → API lists `api:use` ones, so revoking an app from one screen
//! never disconnects it from the other.

use std::collections::HashMap;

use laravel::db::{self, Builder, FromRow, col};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::enums::OAuthScope;
use crate::http::handlers::translate;
use crate::models::{User, php_date};
use crate::services::oauth::DEADLOCK_ATTEMPTS;

/// `mcp.verified_apps`: the verified app's name, and the exact hosts it redirects to.
const VERIFIED_APPS: [(&str, &[&str]); 3] = [
    ("Claude", &["claude.ai"]),
    ("ChatGPT", &["chatgpt.com"]),
    ("Perplexity", &["www.perplexity.ai", "enterprise.perplexity.ai"]),
];

/// One connected app, as the settings screens list it.
#[derive(Debug, Serialize)]
pub struct ConnectedApp {
    pub id: String,
    pub name: String,
    pub verified: bool,
    pub redirect: Option<String>,
    pub scopes: Vec<String>,
    pub connected_at: Option<String>,
    pub last_used_at: Option<String>,
}

impl ConnectedApp {
    /// When the app was last active: its last request, else when it connected.
    fn last_active_at(&self) -> &str {
        self.last_used_at
            .as_deref()
            .or(self.connected_at.as_deref())
            .unwrap_or_default()
    }
}

#[derive(FromRow)]
struct HeldToken {
    client_id: String,
    scopes: Option<String>,
    created_at: Option<Timestamp>,
}

#[derive(FromRow)]
struct Client {
    id: String,
    name: String,
    redirect_uris: String,
}

#[derive(FromRow)]
struct LastUse {
    oauth_client_id: String,
    last_used_at: Option<Timestamp>,
}

/// One row per client, the most recently active first: its name (the
/// verified app's for a verified client), where it redirects, its scopes by name, when it was
/// connected and, for the API, which records the client of every request, when it was last used.
///
/// # Errors
///
/// Fails when the tokens can't be read.
pub async fn for_user(user: &User, scope: OAuthScope) -> laravel::Result<Vec<ConnectedApp>> {
    let now = laravel::now().timestamp();
    let refreshable = db::exists(db::table("oauth_refresh_tokens").filter(
        col("oauth_refresh_tokens.access_token_id").eq(col("oauth_access_tokens.id"))
            & col("oauth_refresh_tokens.revoked").eq(false)
            & col("oauth_refresh_tokens.expires_at").gt(now),
    ));
    let tokens = held("oauth_access_tokens", user, scope)
        .filter(col("oauth_access_tokens.expires_at").gt(now) | refreshable)
        .order_by(col("oauth_access_tokens.created_at").asc())
        .select(["client_id", "scopes", "created_at"])
        .get::<HeldToken>()
        .await?;

    let mut client_ids: Vec<String> = Vec::new();
    let mut by_client: HashMap<String, Vec<HeldToken>> = HashMap::new();
    for token in tokens {
        if !by_client.contains_key(&token.client_id) {
            client_ids.push(token.client_id.clone());
        }
        by_client.entry(token.client_id.clone()).or_default().push(token);
    }

    let clients: HashMap<String, Client> = db::table("oauth_clients")
        .filter(col("id").is_in(client_ids.clone()))
        .select(["id", "name", "redirect_uris"])
        .get::<Client>()
        .await?
        .into_iter()
        .map(|client| (client.id.clone(), client))
        .collect();
    let last_used = last_used_at(user, scope, &client_ids).await?;

    let mut apps: Vec<ConnectedApp> = client_ids
        .into_iter()
        .map(|id| {
            let tokens = &by_client[&id];
            let client = clients.get(&id);
            let redirect_uris = client.map(redirect_uris_of).unwrap_or_default();
            let verified_name = verified_name_for(&redirect_uris);

            ConnectedApp {
                name: verified_name.map_or_else(
                    || client.map_or_else(|| translate("Deleted app"), |client| client.name.clone()),
                    str::to_owned,
                ),
                verified: verified_name.is_some(),
                redirect: redirect_uris.first().map(|uri| redirect_target(uri)),
                scopes: scope_labels(tokens),
                connected_at: tokens[0].created_at.map(php_date::iso8601),
                last_used_at: last_used.get(&id).cloned(),
                id,
            }
        })
        .collect();
    apps.sort_by(|a, b| b.last_active_at().cmp(a.last_active_at()));

    Ok(apps)
}

/// Disconnects a client: revokes every access token, refresh token and pending authorization code
/// it holds for this user under this scope. Returns how many access tokens were revoked.
///
/// # Errors
///
/// Fails when the tokens can't be written.
pub async fn revoke(user: &User, scope: OAuthScope, client_id: &str) -> laravel::Result<u64> {
    let now = laravel::now().timestamp();

    db::transaction_with_attempts(DEADLOCK_ATTEMPTS, async |_| {
        let token_ids: Vec<String> = held("oauth_access_tokens", user, scope)
            .filter(col("client_id").eq(client_id))
            .lock_for_update()
            .pluck("id")
            .await?;

        db::table("oauth_refresh_tokens")
            .filter(col("access_token_id").is_in(token_ids.clone()))
            .update(db::values! { revoked: true })
            .await?;
        held("oauth_auth_codes", user, scope)
            .filter(col("client_id").eq(client_id))
            .update(db::values! { revoked: true })
            .await?;

        db::table("oauth_access_tokens")
            .filter(col("id").is_in(token_ids))
            .update(db::values! { revoked: true, updated_at: now })
            .await
    })
    .await
}

/// The user's unrevoked tokens or codes carrying the scope.
fn held(table: &'static str, user: &User, scope: OAuthScope) -> Builder {
    db::table(table).filter(
        col(format!("{table}.user_id")).eq(user.id)
            & col(format!("{table}.revoked")).eq(false)
            & col(format!("{table}.scopes")).json_contains(scope.value()),
    )
}

/// When the API last saw each client: only the API records the client of a request.
async fn last_used_at(
    user: &User,
    scope: OAuthScope,
    client_ids: &[String],
) -> laravel::Result<HashMap<String, String>> {
    if scope != OAuthScope::Api || client_ids.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(db::table("api_requests")
        .filter(col("user_id").eq(user.id) & col("oauth_client_id").is_in(client_ids.to_vec()))
        .select(("oauth_client_id", db::raw!("max(created_at)").alias("last_used_at")))
        .group_by(["oauth_client_id"])
        .get::<LastUse>()
        .await?
        .into_iter()
        .filter_map(|row| Some((row.oauth_client_id, php_date::iso8601(row.last_used_at?))))
        .collect())
}

/// The scopes of all the client's tokens by name, each once.
fn scope_labels(tokens: &[HeldToken]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for token in tokens {
        let scopes: Vec<String> = token
            .scopes
            .as_deref()
            .and_then(|scopes| serde_json::from_str(scopes).ok())
            .unwrap_or_default();
        for scope in scopes {
            let label = OAuthScope::try_from_value(&scope).map_or(scope, OAuthScope::label);
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
    }

    labels
}

fn redirect_uris_of(client: &Client) -> Vec<String> {
    serde_json::from_str(&client.redirect_uris).unwrap_or_default()
}

/// `VerifiedOAuthApps::nameFor`: the verified app every one of the redirect URIs belongs to.
#[must_use]
pub fn verified_name_for(redirect_uris: &[String]) -> Option<&'static str> {
    if redirect_uris.is_empty() {
        return None;
    }

    VERIFIED_APPS
        .into_iter()
        .find(|(_, hosts)| redirect_uris.iter().all(|uri| reaches_only(uri, hosts)))
        .map(|(name, _)| name)
}

/// Whether the URI is `https` on the default port, with no credentials, and its host is exactly
/// one of the hosts (no subdomains).
fn reaches_only(uri: &str, hosts: &[&str]) -> bool {
    let Some(parts) = UrlParts::parse(uri) else {
        return false;
    };

    parts.scheme.eq_ignore_ascii_case("https")
        && !parts.has_credentials
        && parts.port.is_none_or(|port| port == 443)
        && hosts.contains(&parts.host.to_ascii_lowercase().as_str())
}

/// `RedirectTarget::display`: `scheme://host[:port]` for a URI with a host, or the whole URI when
/// it has none (a custom scheme such as `myapp:callback`).
#[must_use]
pub fn redirect_target(uri: &str) -> String {
    match UrlParts::parse(uri) {
        Some(parts) => match parts.port {
            Some(port) => format!("{}://{}:{port}", parts.scheme, parts.host),
            None => format!("{}://{}", parts.scheme, parts.host),
        },
        None => uri.to_owned(),
    }
}

/// The parts of a URI PHP's `parse_url` reads, for one with a scheme and a host. A port that isn't
/// a number makes `parse_url` fail, and so this.
struct UrlParts<'a> {
    scheme: &'a str,
    host: &'a str,
    port: Option<u16>,
    has_credentials: bool,
}

impl<'a> UrlParts<'a> {
    fn parse(uri: &'a str) -> Option<Self> {
        let (scheme, rest) = uri.split_once("://")?;
        let valid_scheme = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
        if scheme.is_empty() || !scheme.chars().all(valid_scheme) {
            return None;
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let (has_credentials, address) = match authority.rsplit_once('@') {
            Some((_, address)) => (true, address),
            None => (false, authority),
        };
        let port_at = if address.starts_with('[') {
            address.find("]:").map(|at| at + 1)
        } else {
            address.rfind(':')
        };
        let (host, port) = match port_at {
            Some(at) if at + 1 == address.len() => (&address[..at], None),
            Some(at) => (&address[..at], Some(address[at + 1..].parse().ok()?)),
            None => (address, None),
        };
        if host.is_empty() {
            return None;
        }

        Some(Self {
            scheme,
            host,
            port,
            has_credentials,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uris(uris: &[&str]) -> Vec<String> {
        uris.iter().map(|uri| (*uri).to_owned()).collect()
    }

    #[test]
    fn verifies_a_client_whose_every_redirect_uri_reaches_one_apps_hosts() {
        for (redirect_uris, app) in [
            (&["https://claude.ai/api/mcp/auth_callback"][..], "Claude"),
            (&["https://chatgpt.com/connector_platform_oauth_redirect"], "ChatGPT"),
            (
                &["https://www.perplexity.ai/rest/connections/oauth_callback"],
                "Perplexity",
            ),
            (
                &["https://enterprise.perplexity.ai/rest/connections/oauth_callback"],
                "Perplexity",
            ),
            (
                &[
                    "https://www.perplexity.ai/rest/connections/oauth_callback",
                    "https://enterprise.perplexity.ai/rest/connections/oauth_callback",
                ],
                "Perplexity",
            ),
            (
                &["https://claude.ai/api/mcp/auth_callback", "https://claude.ai/other"],
                "Claude",
            ),
            (&["https://claude.ai:443/api/mcp/auth_callback"], "Claude"),
            (&["HTTPS://CLAUDE.AI/api/mcp/auth_callback"], "Claude"),
        ] {
            assert_eq!(verified_name_for(&uris(redirect_uris)), Some(app), "{redirect_uris:?}");
        }
    }

    #[test]
    fn does_not_verify_a_client_that_could_send_the_code_anywhere_else() {
        for redirect_uris in [
            &[][..],
            &[
                "https://claude.ai/api/mcp/auth_callback",
                "http://localhost:8080/callback",
            ],
            &[
                "https://claude.ai/api/mcp/auth_callback",
                "https://chatgpt.com/callback",
            ],
            &["https://claude.ai.evil.com/callback"],
            &["https://evil.claude.ai/callback"],
            &["https://www.perplexity.ai.evil.com/rest/connections/oauth_callback"],
            &["https://evil.perplexity.ai/rest/connections/oauth_callback"],
            &["https://evil.com/claude.ai"],
            &["http://claude.ai/api/mcp/auth_callback"],
            &["https://claude.ai:8443/api/mcp/auth_callback"],
            &["https://x@claude.ai/api/mcp/auth_callback"],
            &["https://x:y@claude.ai/api/mcp/auth_callback"],
            &["claude://claude.ai/callback"],
            &["http://localhost:3000/callback"],
            &["claude.ai"],
        ] {
            assert_eq!(verified_name_for(&uris(redirect_uris)), None, "{redirect_uris:?}");
        }
    }

    #[test]
    fn a_redirect_is_shown_as_its_origin() {
        assert_eq!(
            redirect_target("https://budget-sync.test/callback?x=1"),
            "https://budget-sync.test"
        );
        assert_eq!(
            redirect_target("http://localhost:8123/callback"),
            "http://localhost:8123"
        );
        assert_eq!(redirect_target("https://[::1]:8080/x"), "https://[::1]:8080");
        assert_eq!(redirect_target("myapp:callback"), "myapp:callback");
        assert_eq!(redirect_target("https://claude.ai:abc/x"), "https://claude.ai:abc/x");
    }
}
