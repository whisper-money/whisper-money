//! The apps that sign users in (`oauth_clients`), as Passport's `ClientRepository` reads them.

use std::sync::LazyLock;

use laravel::db::{self, FromRow, col};
use laravel::hash;
use laravel::str::Uuid;
use regex::Regex;
use serde_json::Value;

/// A client that wasn't revoked.
#[derive(Clone, Debug)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
    grant_types: Vec<String>,
    secret: Option<String>,
}

#[derive(FromRow)]
struct Row {
    id: String,
    name: String,
    secret: Option<String>,
    redirect_uris: String,
    grant_types: String,
}

impl Client {
    /// `findActive()`.
    ///
    /// # Errors
    ///
    /// Fails when the client can't be read.
    pub async fn find_active(id: &str) -> laravel::Result<Option<Self>> {
        if Uuid::parse_str(id).is_err() {
            return Ok(None);
        }

        Ok(db::table("oauth_clients")
            .filter(col("id").eq(id) & col("revoked").eq(false))
            .select(["id", "name", "secret", "redirect_uris", "grant_types"])
            .first::<Row>()
            .await?
            .map(|row| Self {
                id: row.id,
                name: row.name,
                redirect_uris: stored_redirect_uris(&row.redirect_uris),
                grant_types: serde_json::from_str(&row.grant_types).unwrap_or_default(),
                secret: row.secret.filter(|secret| !secret.is_empty()),
            }))
    }

    /// Whether the client holds a secret. One that doesn't has to use PKCE.
    #[must_use]
    pub const fn is_confidential(&self) -> bool {
        self.secret.is_some()
    }

    #[must_use]
    pub fn supports(&self, grant_type: &str) -> bool {
        self.grant_types.iter().any(|supported| supported == grant_type)
    }

    pub async fn has_secret(&self, secret: &str) -> bool {
        match &self.secret {
            Some(hashed) => hash::check(secret, hashed).await,
            None => false,
        }
    }

    /// `RedirectUriValidator`: exactly one of the client's URIs, or, on the loopback address of an
    /// app running on the user's machine, one of them on any port (RFC 8252).
    #[must_use]
    pub fn may_redirect_to(&self, uri: &str) -> bool {
        match without_loopback_port(uri) {
            Some(portless) => self
                .redirect_uris
                .iter()
                .any(|allowed| without_loopback_port(allowed).as_ref() == Some(&portless)),
            None => self.redirect_uris.iter().any(|allowed| allowed == uri),
        }
    }
}

/// A client's `redirect_uris`: a list, or the values of an object, which registering accepts too.
#[must_use]
pub fn stored_redirect_uris(column: &str) -> Vec<String> {
    match serde_json::from_str(column) {
        Ok(Value::Array(uris)) => texts(uris),
        Ok(Value::Object(uris)) => texts(uris.into_iter().map(|(_, uri)| uri)),
        _ => Vec::new(),
    }
}

fn texts(values: impl IntoIterator<Item = Value>) -> Vec<String> {
    values
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

static LOOPBACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:http)://([^/?#@]*@)?(127\.0\.0\.1|\[::1\])(?::[0-9]*)?([/?#].*)?$").expect("a valid pattern")
});

/// A URI on `http://127.0.0.1` or `http://[::1]` less its port, or none for any other.
fn without_loopback_port(uri: &str) -> Option<String> {
    let parts = LOOPBACK.captures(uri)?;
    let part = |index| parts.get(index).map_or("", |part| part.as_str());

    Some(format!("http://{}{}{}", part(1), part(2), part(3)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client_of(redirect_uris: &[&str]) -> Client {
        Client {
            id: String::new(),
            name: String::new(),
            redirect_uris: redirect_uris.iter().map(|uri| (*uri).to_owned()).collect(),
            grant_types: Vec::new(),
            secret: None,
        }
    }

    #[test]
    fn redirect_uris_stored_under_keys_are_read_as_a_list() {
        let uris = ["https://claude.ai/cb"];

        assert_eq!(stored_redirect_uris(r#"["https:\/\/claude.ai\/cb"]"#), uris);
        assert_eq!(stored_redirect_uris(r#"{"web":"https:\/\/claude.ai\/cb"}"#), uris);
        assert!(stored_redirect_uris("").is_empty());
    }

    #[test]
    fn a_redirect_uri_matches_exactly_but_for_a_loopback_port() {
        let client = client_of(&[
            "https://claude.ai/callback",
            "http://127.0.0.1/cb",
            "http://localhost:1/cb",
        ]);

        for allowed in [
            "https://claude.ai/callback",
            "http://127.0.0.1/cb",
            "http://127.0.0.1:53682/cb",
            "http://localhost:1/cb",
        ] {
            assert!(client.may_redirect_to(allowed), "{allowed}");
        }
        for refused in [
            "https://claude.ai/callback/",
            "https://claude.ai/callback?next=/",
            "https://claude.ai:443/callback",
            "https://claude.ai.evil.test/callback",
            "https://127.0.0.1/cb",
            "http://127.0.0.1:1@evil.test/cb",
            "http://127.0.0.1.evil.test/cb",
            "http://127.0.0.1:1/other",
            "http://[::1]:1/cb",
            "http://localhost:2/cb",
            "",
        ] {
            assert!(!client.may_redirect_to(refused), "{refused}");
        }
    }
}
