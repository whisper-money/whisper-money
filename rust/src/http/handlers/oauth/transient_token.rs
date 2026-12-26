use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::session::Session;

use crate::models::User;
use crate::services::oauth::transient_token;

// @parity route:POST /oauth/token/refresh
pub async fn store(user: Auth<User>, session: Session) -> laravel::Result<Response> {
    let user = user.user().await?.ok_or_else(|| laravel::abort(401))?;

    Ok("Refreshed."
        .into_response()
        .with_cookie(transient_token::cookie(&user.id.to_string(), &session)?))
}
