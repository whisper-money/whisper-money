pub mod api_v1;
pub mod auth_entry_point;
pub mod handlers;
pub mod middleware;
pub mod redirects;

use laravel::prelude::*;

use crate::models::User;

/// The logged-in user as the request's middleware left it: a middleware that writes to the user
/// (such as `set_locale`) hands the updated row on in the request's extensions,
/// since the request keeps the user it loaded first.
///
/// # Errors
///
/// Fails when the session guard can't load the user.
pub async fn current_user(request: &Request) -> laravel::Result<Option<User>> {
    if let Some(user) = request.extension::<User>() {
        return Ok(Some(user.clone()));
    }

    request.user().await
}
