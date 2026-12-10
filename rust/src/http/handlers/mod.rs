pub mod account_balances;
pub mod auth;
pub mod pages;
pub mod settings;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;

use laravel::prelude::*;

use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::concerns::SoftDeletes;

/// Back to the page the request came from: Laravel's `back()`, which takes the `Referer` from any
/// origin, as PHP does, where the framework's own redirect keeps to the app's.
pub fn back(request: &Request) -> Redirect {
    Redirect::to(previous_url(request))
}

/// The page the request came from: Laravel's `url()->previous()`. The `Referer` wins, then the
/// last page the session saw, then the app's root.
pub fn previous_url(request: &Request) -> String {
    request
        .header("referer")
        .map(str::to_owned)
        .or_else(|| request.session().ok()?.previous_url())
        .unwrap_or_else(|| laravel::url::to("/"))
}

/// [`previous_url`] as a path without its query string: Laravel's `url()->previousPath()`.
pub fn previous_path(request: &Request) -> String {
    let previous = previous_url(request);
    let without_query = previous.split('?').next().unwrap_or_default().trim_end_matches('/');
    let root = laravel::url::to("/");
    let path = without_query.replace(root.trim_end_matches('/'), "");

    if path.is_empty() { "/".to_owned() } else { path }
}

/// `__($key)` in the request's language.
pub fn translate(key: &str) -> String {
    Translations::of(&current_language()).get(key)
}

/// A soft-deleted row bound from the route is a `404`, as PHP's route model binding leaves
/// trashed rows out.
///
/// # Errors
///
/// Fails with a `404` when the row is soft-deleted.
pub fn undeleted<M: SoftDeletes>(model: M) -> laravel::Result<M> {
    if model.is_deleted() {
        return Err(laravel::abort(404));
    }

    Ok(model)
}
