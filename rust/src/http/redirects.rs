//! Laravel's redirects back to the page a request came from.

use laravel::prelude::*;

/// Back to the page the request came from: Laravel's `back()`, which takes the `Referer` from any
/// origin, as PHP does, where the framework's own redirect keeps to the app's.
pub fn back(request: &Request) -> Redirect {
    Redirect::to(previous_url(request))
}

/// [`back`], or `fallback` when nothing says where the request came from: Laravel's
/// `back(fallback: ...)`.
pub fn back_or(request: &Request, fallback: &str) -> Redirect {
    Redirect::to(sent_from(request).unwrap_or_else(|| fallback.to_owned()))
}

/// The page the request came from: Laravel's `url()->previous()`. The `Referer` wins, then the
/// last page the session saw, then the app's root, which `url('/')` writes without a trailing slash.
pub fn previous_url(request: &Request) -> String {
    sent_from(request).unwrap_or_else(|| laravel::url::to("/").trim_end_matches('/').to_owned())
}

fn sent_from(request: &Request) -> Option<String> {
    request
        .header("referer")
        .map(str::to_owned)
        .or_else(|| request.session().ok()?.previous_url())
}

/// [`previous_url`] as a path without its query string: Laravel's `url()->previousPath()`, which
/// leaves a `Referer` on another site whole.
pub fn previous_path(request: &Request) -> String {
    let previous = previous_url(request);
    let without_query = previous
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    let root = laravel::url::to("/");
    let path = without_query
        .strip_prefix(root.trim_end_matches('/'))
        .unwrap_or(without_query);

    if path.is_empty() {
        "/".to_owned()
    } else {
        path.to_owned()
    }
}
