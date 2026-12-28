//! `App\Http\Controllers\Settings\ApiTokenController`: Settings → API, the user's personal API
//! tokens (`api:*` abilities) and the OAuth apps connected to the API. MCP and wildcard tokens are
//! managed from the AI Connector screen and never show up here.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::time::{Timestamp, ToSpan};
use laravel::validation::{Rules, ValidRequest, ValidatesRequest};
use serde_json::{Value, json};

use super::access_tokens::{RotateAccessToken, Screen, reissue};
use crate::config::accounts::Accounts;
use crate::enums::{AccessTokenType, ApiTokenExpiry};
use crate::http::session_users::CurrentPassword;
use crate::models::{PersonalAccessToken, User, model_date};

const SCREEN: Screen = Screen {
    surface: AccessTokenType::Api,
    flash_key: "api_token",
    path: "/settings/api",
};

/// `StoreApiTokenRequest`: a name, the access (`read` or `read_write`), the current password and
/// the lifetime, 90 days when left out. Only a Standard account may create one: the API answers
/// anyone else with a `403`, so a token minted on a free plan would be useless.
// @parity form-request:App\Http\Requests\Settings\StoreApiTokenRequest
#[laravel::input]
pub struct StoreApiToken {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, one_of(["read", "read_write"]))]
    scope: String,
    #[validate(required)]
    #[allow(dead_code)]
    password: laravel::hash::Password,
    #[validate(one_of(["30_days", "90_days", "1_year", "never"]))]
    expiry: Option<String>,
}

impl ValidatesRequest for StoreApiToken {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        match request.user::<User>().await? {
            Some(user) => user.has_pro_plan().await,
            None => Ok(false),
        }
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("password", [CurrentPassword::of(request).await?]))
    }
}

/// The tokens, the connected OAuth apps, the base URL and the one-time plaintext when a token was
/// just created or rotated. Hidden from the shared demo and press accounts, which the API refuses
/// anyway.
// @parity route:GET /settings/api
// @parity inertia:settings/api
pub async fn index(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Page> {
    if user.is_restricted_shared_account(&Accounts::current().await?) {
        laravel::abort!(404);
    }

    let now = laravel::now().timestamp();
    let tokens: Vec<Value> = SCREEN
        .tokens(&user)
        .await?
        .iter()
        .map(|token| {
            let mut row = SCREEN.row(token);
            row.insert(
                "expires_at".to_owned(),
                json!(token.expires_at.map(model_date::iso8601)),
            );
            row.insert("expired".to_owned(), json!(token.expires_at.is_some_and(|at| at < now)));
            Value::Object(row)
        })
        .collect();

    Ok(inertia::render(
        "settings/api",
        props! {
            "connectedApps" => SCREEN.connected_apps(&user).await?,
            "tokens" => tokens,
            "baseUrl" => crate::http::app_url("/api/v1").await?,
            "docsUrl" => crate::http::app_url("/documentation/api").await?,
            "newToken" => session.get::<String>(SCREEN.flash_key),
        },
    ))
}

/// Creates a token and flashes its plaintext once: only its hash is stored. A `read` token
/// carries `api:read`; a `read_write` one adds `api:write`.
// @parity route:POST /settings/api/tokens
pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    input: ValidRequest<StoreApiToken>,
) -> laravel::Result<Redirect> {
    let (form, _) = input.into_parts();
    let expiry = form
        .expiry
        .as_deref()
        .and_then(ApiTokenExpiry::try_from_value)
        .unwrap_or(ApiTokenExpiry::DEFAULT);

    let (_, plain) = PersonalAccessToken::issue(
        &user,
        &form.name,
        SCREEN.abilities_for(&form.scope),
        expiry.expires_at(),
    )
    .await?;
    session.flash(SCREEN.flash_key, plain);

    Ok(SCREEN.to_index())
}

/// Revokes (deletes) a token the user owns. Allowed on any plan, so a lapsed subscription never
/// stands in the way of cutting off access.
// @parity route:DELETE /settings/api/tokens/{token}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    token: PersonalAccessToken,
) -> laravel::Result<Redirect> {
    SCREEN.revoke(&user, &token).await
}

/// Rotates a token: a fresh secret with the same name and abilities, whose expiry keeps the
/// lifetime it was created with, counted from now; a token that never expired still never does.
/// Like creating one, it needs a Standard plan; revoking does not.
// @parity route:POST /settings/api/tokens/{token}/rotate
pub async fn rotate(
    Authenticated(user): Authenticated<User>,
    token: PersonalAccessToken,
    session: Session,
    _input: ValidRequest<RotateAccessToken>,
) -> laravel::Result<Redirect> {
    SCREEN.authorize(&user, &token)?;
    if !user.has_pro_plan().await? {
        laravel::abort!(403);
    }

    let plain = reissue(&user, &token, renewed_expiry(&token)).await?;
    session.flash(SCREEN.flash_key, plain);

    Ok(SCREEN.to_index())
}

/// The expiry of a rotated token: the lifetime it was created with, counted from now. A token
/// without a creation date (PHP would fail on it) gets the default lifetime.
fn renewed_expiry(token: &PersonalAccessToken) -> Option<Timestamp> {
    let expires_at = token.expires_at?;
    let Some(created_at) = token.created_at else {
        return ApiTokenExpiry::DEFAULT.expires_at();
    };
    let lifetime = expires_at.as_second() - created_at.as_second();

    Some(laravel::now().timestamp() + lifetime.seconds())
}

/// Disconnects an OAuth app from the API: revokes all its `api:use` tokens for this user. Allowed
/// on any plan, like revoking a token, and a no-op for an app already disconnected.
// @parity route:DELETE /settings/api/apps/{client}
pub async fn destroy_app(
    Authenticated(user): Authenticated<User>,
    Params(client): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    SCREEN.disconnect(&user, &client, &request).await
}
