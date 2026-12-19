use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::services::documentation;
use crate::services::marketing::{comparison_pages, content};
use crate::support::php_str;

/// A path that matches no route in PHP: one only the web fallback takes here, or one Rust's
/// wildcard routes would take where PHP's router refuses it, a documentation slug
/// `->where('slug', '[A-Za-z0-9_/-]+')` turns down or a comparison slug that is not one of the
/// pages published in that language (`->whereIn('slug', …)`), the path read decoded as PHP matches
/// it. PHP answers it `404` before any of the `web` group runs: no session, so a `?lang=` on it is
/// not remembered. Hence this check, first in the group.
#[middleware]
pub async fn reject_unrouted_paths(request: Request, next: Next) -> laravel::Result<Response> {
    let fallback = request
        .current_route()
        .is_some_and(|route| route.uri().ends_with("{fallback}"));
    let path = php_str::rawurldecode(request.path());
    let path = path.trim_start_matches('/');
    if fallback || refuses(path) {
        laravel::abort!(404);
    }

    Ok(next.run(request).await)
}

fn refuses(path: &str) -> bool {
    if let Some(slug) = path.strip_prefix("documentation/") {
        return !slug.trim_end_matches('/').is_empty() && documentation::route_slug(slug).is_none();
    }

    content().base_paths.iter().any(|(locale, base)| {
        path.strip_prefix(base.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|slug| comparison_pages::route_slug(locale, slug).is_none())
    })
}
