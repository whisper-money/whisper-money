use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::http::handlers::documentation::documentation_slug;
use crate::support::php_str;

/// A documentation path whose slug `->where('slug', '[A-Za-z0-9_/-]+')` refuses (read decoded, as PHP matches it) matches none of
/// PHP's routes, so it is a `404` before any of the `web` group runs: no session, so a `?lang=` on
/// it is not remembered. Rust's `/documentation/{*slug}` takes any slug, hence this check, first
/// in the group.
#[middleware]
pub async fn reject_unrouted_documentation_paths(request: Request, next: Next) -> laravel::Result<Response> {
    let path = php_str::rawurldecode(request.path());
    if let Some(path) = path.trim_start_matches('/').strip_prefix("documentation/")
        && !path.trim_end_matches('/').is_empty()
        && documentation_slug(path).is_none()
    {
        laravel::abort!(404);
    }

    Ok(next.run(request).await)
}
