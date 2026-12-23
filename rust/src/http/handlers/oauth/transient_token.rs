use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::session::Session;

use crate::models::User;
use crate::services::oauth::transient_token;

/// Partial: the cookie it sets doesn't open the API or the MCP server, which take a bearer token,
/// and signing out leaves it until it expires, where Passport forgets it.
// @parity route:POST /oauth/token/refresh partial
pub async fn store(user: Auth<User>, session: Session) -> laravel::Result<Response> {
    let user = user.user().await?.ok_or_else(|| laravel::abort(401))?;

    Ok("Refreshed."
        .into_response()
        .with_cookie(transient_token::cookie(&user.id.to_string(), &session)?))
}
