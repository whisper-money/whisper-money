pub mod api_v1;
pub mod auth_entry_point;
pub mod error_pages;
pub mod handlers;
pub mod middleware;
pub mod redirects;
pub mod seo;
pub mod session_users;
pub mod validation_errors;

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

/// An absolute URL on the app's own address (`APP_URL`), as `url()` gives it in PHP, where the
/// request's host is the app's.
///
/// # Errors
///
/// Fails when a parity test's config can't be read.
// @parity config:app.url
pub async fn app_url(path: &str) -> laravel::Result<String> {
    let root: String = crate::parity::config("app.url", || laravel::config().app.url.clone()).await?;

    Ok(format!("{}{path}", root.trim_end_matches('/')))
}
