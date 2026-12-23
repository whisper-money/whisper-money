//! `App\Http\Controllers\Settings\McpTokenController`: Settings → AI Connector, the user's MCP
//! tokens (`mcp:*` abilities, and the `*` wildcard, which also authenticates at `/mcp`) and the
//! OAuth apps connected to the MCP server. API tokens are never managed from here.

use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::{Rules, ValidRequest, ValidatesRequest};
use serde_json::Value;

use super::access_tokens::{RotateAccessToken, Screen, reissue};
use crate::config::accounts::Accounts;
use crate::enums::AccessTokenType;
use crate::http::session_users::CurrentPassword;
use crate::models::{PersonalAccessToken, User};

const SCREEN: Screen = Screen {
    surface: AccessTokenType::Mcp,
    flash_key: "mcp_token",
    path: "/settings/mcp",
    lists_wildcard: true,
};

/// `StoreMcpTokenRequest`: a name, the access (`read` or `read_write`) and the current password.
/// Any plan may create one: each tool checks the plan when it runs.
// @parity form-request:App\Http\Requests\Settings\StoreMcpTokenRequest
#[laravel::input]
pub struct StoreMcpToken {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, one_of(["read", "read_write"]))]
    scope: String,
    #[validate(required)]
    #[allow(dead_code)]
    password: Password,
}

impl ValidatesRequest for StoreMcpToken {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("password", [CurrentPassword::of(request).await?]))
    }
}

/// The tokens, the connected OAuth apps, the connection details and the one-time plaintext when a
/// token was just created or rotated. Hidden from the demo account only: the press account is
/// meant to hand out MCP tokens.
// @parity route:GET /settings/mcp
// @parity inertia:settings/mcp
pub async fn index(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Page> {
    if user.is_restricted_demo_account(&Accounts::current().await?) {
        laravel::abort!(404);
    }

    let tokens: Vec<Value> = SCREEN
        .tokens(&user)
        .await?
        .iter()
        .map(|token| Value::Object(SCREEN.row(token)))
        .collect();

    Ok(inertia::render(
        "settings/mcp",
        props! {
            "connectedApps" => SCREEN.connected_apps(&user).await?,
            "tokens" => tokens,
            "serverUrl" => crate::http::app_url("/mcp").await?,
            "oauthUrl" => crate::http::app_url("/mcp/oauth").await?,
            "newToken" => session.get::<String>(SCREEN.flash_key),
        },
    ))
}

/// Creates a token, which never expires, and flashes its plaintext once. A `read` token can only
/// analyse data; a `read_write` one also carries `mcp:write`, unlocking the write tools.
// @parity route:POST /settings/mcp/tokens
pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    input: ValidRequest<StoreMcpToken>,
) -> laravel::Result<Redirect> {
    let (form, _) = input.into_parts();

    let (_, plain) = PersonalAccessToken::issue(&user, &form.name, SCREEN.abilities_for(&form.scope), None).await?;
    session.flash(SCREEN.flash_key, plain);

    Ok(SCREEN.to_index())
}

// @parity route:DELETE /settings/mcp/tokens/{token}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    token: PersonalAccessToken,
) -> laravel::Result<Redirect> {
    SCREEN.revoke(&user, &token).await
}

/// Rotates a token: a fresh secret with the same name and abilities, and so the `wm_mcp_` prefix,
/// so a leaked token can be replaced without reconfiguring intent.
// @parity route:POST /settings/mcp/tokens/{token}/rotate
pub async fn rotate(
    Authenticated(user): Authenticated<User>,
    token: PersonalAccessToken,
    session: Session,
    _input: ValidRequest<RotateAccessToken>,
) -> laravel::Result<Redirect> {
    SCREEN.authorize(&user, &token)?;

    let plain = reissue(&user, &token, None).await?;
    session.flash(SCREEN.flash_key, plain);

    Ok(SCREEN.to_index())
}

// @parity route:DELETE /settings/mcp/apps/{client}
pub async fn destroy_app(
    Authenticated(user): Authenticated<User>,
    Params(client): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    SCREEN.disconnect(&user, &client, &request).await
}
