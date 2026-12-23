//! What guards the MCP endpoint of the clients that sign in with OAuth: `auth:api`,
//! `CheckToken:mcp:use`, `throttle:mcp` and laravel/mcp's `AddWwwAuthenticateHeader`.

use laravel::http::{Next, middleware};
use laravel::prelude::*;
use serde_json::json;

use super::api_v1::throttled;
use crate::config::accounts::Accounts;
use crate::enums::OAuthScope;
use crate::http::handlers::oauth::discovery;
use crate::http::{auth_entry_point, current_user};
use crate::models::User;
use crate::services::oauth::access_token::AccessToken;
use crate::services::oauth::transient_token;

/// Lets a request through as the user of its OAuth access token, which must carry `mcp:use`: an API
/// app's token gets a `403`. Without a bearer token, the `laravel_token` cookie stands for its user,
/// with every scope. Without a valid one of either, a `401` names the metadata the client finds the
/// authorization server with, which is how Claude and ChatGPT start signing in.
#[middleware]
pub async fn authenticate_mcp_oauth(mut request: Request, next: Next) -> laravel::Result<Response> {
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
