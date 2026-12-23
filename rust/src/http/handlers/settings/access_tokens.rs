//! `Settings\Concerns\ManagesAccessTokens` and `ManagesConnectedApps`: what the screens managing
//! one surface's personal access tokens (Settings → API, Settings → AI Connector) share. Each lists,
//! rotates and revokes only its own tokens, so a token of one surface is never touched from the
//! other.

use laravel::db;
use laravel::hash::Password;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, Rules, ValidatesRequest};
use serde_json::{Value, json};

use crate::enums::AccessTokenType;
use crate::http::handlers::translate;
use crate::http::session_users::CurrentPassword;
use crate::models::{PersonalAccessToken, USER_MORPH_CLASS, User, php_date};
use crate::services::connected_apps;

/// One settings screen: the surface it hands tokens out for, and where it lives.
#[derive(Clone, Copy)]
pub struct Screen {
    pub surface: AccessTokenType,
    /// The session key the new plaintext is flashed under.
    pub flash_key: &'static str,
    pub path: &'static str,
    /// Whether the `*` wildcard token is listed here too (it also authenticates at `/mcp`).
    pub lists_wildcard: bool,
}

impl Screen {
    /// Whether the token is listed and manageable on this screen.
    #[must_use]
    pub fn manages(self, token: &PersonalAccessToken) -> bool {
        let abilities = token.ability_list();

        self.surface.matches(&abilities) || (self.lists_wildcard && abilities.iter().any(|ability| ability == "*"))
    }

    /// The abilities for the scope picked in the form: `read` grants `<surface>:read`,
    /// `read_write` adds `<surface>:write`.
    #[must_use]
    pub fn abilities_for(self, scope: &str) -> Vec<String> {
        let surface = self.surface.value();
        if scope == "read_write" {
            vec![format!("{surface}:read"), format!("{surface}:write")]
        } else {
            vec![format!("{surface}:read")]
        }
    }

    /// The user's tokens of this screen, newest first.
    ///
    /// # Errors
    ///
    /// Fails when the tokens can't be read.
    pub async fn tokens(self, user: &User) -> laravel::Result<Vec<PersonalAccessToken>> {
        Ok(PersonalAccessToken::query()
            .filter(
                PersonalAccessToken::tokenable_id.eq(user.id)
                    & PersonalAccessToken::tokenable_type.eq(USER_MORPH_CLASS),
            )
            .order_by(PersonalAccessToken::created_at.desc())
            .get()
            .await?
            .into_iter()
            .filter(|token| self.manages(token))
            .collect())
    }

    /// A token as the screen lists it.
    #[must_use]
    pub fn row(self, token: &PersonalAccessToken) -> serde_json::Map<String, Value> {
        let write = format!("{}:write", self.surface.value());
        let scope = if token.can(&write) { "read_write" } else { "read" };

        serde_json::Map::from_iter([
            ("id".to_owned(), json!(token.id)),
            ("name".to_owned(), json!(token.name)),
            ("scope".to_owned(), json!(scope)),
            ("created_at".to_owned(), json!(token.created_at.map(php_date::iso8601))),
            (
                "last_used_at".to_owned(),
                json!(token.last_used_at.map(php_date::iso8601)),
            ),
        ])
    }

    /// The OAuth apps connected to this surface.
    ///
    /// # Errors
    ///
    /// Fails when the tokens can't be read.
    pub async fn connected_apps(self, user: &User) -> laravel::Result<Vec<connected_apps::ConnectedApp>> {
        connected_apps::for_user(user, self.surface.oauth_scope()).await
    }

    /// The token must be the user's (`403` otherwise) and managed from this screen (`404`).
    ///
    /// # Errors
    ///
    /// Fails with the `403` or the `404`.
    pub fn authorize(self, user: &User, token: &PersonalAccessToken) -> laravel::Result<()> {
        if token.tokenable_id != user.id || token.tokenable_type != USER_MORPH_CLASS {
            laravel::abort!(403);
        }
        if !self.manages(token) {
            laravel::abort!(404);
        }

        Ok(())
    }

    /// Revokes (deletes) a token the user owns, on any plan.
    ///
    /// # Errors
    ///
    /// Fails as [`Screen::authorize`] does, or when the token can't be deleted.
    pub async fn revoke(self, user: &User, token: &PersonalAccessToken) -> laravel::Result<Redirect> {
        self.authorize(user, token)?;
        PersonalAccessToken::query()
            .filter(PersonalAccessToken::id.eq(token.id))
            .delete()
            .await?;

        Ok(self.to_index())
    }

    /// Disconnects an OAuth app from this surface: revokes all its tokens under the surface's
    /// scope for this user. Allowed on any plan, like revoking a token, and a no-op for an app
    /// already disconnected (a second click, another tab).
    ///
    /// # Errors
    ///
    /// Fails when the tokens can't be written.
    pub async fn disconnect(self, user: &User, client: &str, request: &Request) -> laravel::Result<Redirect> {
        connected_apps::revoke(user, self.surface.oauth_scope(), client).await?;

        Ok(crate::http::redirects::back(request))
    }

    /// Where the screen redirects after a change.
    pub fn to_index(self) -> Redirect {
        Redirect::to(laravel::url::to(self.path))
    }
}

/// Revokes the token and issues a fresh secret with the same name and abilities (and so the same
/// prefix), in one transaction, so a failure never leaves both alive. An expired token is refused:
/// rotating it would hand out a working secret for access that has already ended. Returns the new
/// plaintext.
///
/// # Errors
///
/// Fails with a `token` validation error for an expired token, or when the tokens can't be written.
pub async fn reissue(
    user: &User,
    token: &PersonalAccessToken,
    expires_at: Option<Timestamp>,
) -> laravel::Result<String> {
    if token.is_expired() {
        return Err(InvalidInput::new()
            .with(
                "token",
                translate("This token has expired and cannot be rotated. Create a new one instead."),
            )
            .into());
    }

    db::transaction(async |_| {
        let (_, plain) = PersonalAccessToken::issue(user, &token.name, token.ability_list(), expires_at).await?;
        PersonalAccessToken::query()
            .filter(PersonalAccessToken::id.eq(token.id))
            .delete()
            .await?;

        Ok(plain)
    })
    .await
}

/// `RotateAccessTokenRequest`: rotating issues a fresh secret, so it needs the current password,
/// like creating one. Ownership and plan are checked by the handler.
// @parity form-request:App\Http\Requests\Settings\RotateAccessTokenRequest
#[laravel::input]
pub struct RotateAccessToken {
    #[validate(required)]
    #[allow(dead_code)]
    password: Password,
}

impl ValidatesRequest for RotateAccessToken {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("password", [CurrentPassword::of(request).await?]))
    }
}
