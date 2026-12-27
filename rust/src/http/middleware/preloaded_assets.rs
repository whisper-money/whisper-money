use laravel::http::{HeaderValue, Next, header, middleware};
use laravel::prelude::*;

use crate::support::vite;

/// `AddLinkHeadersForPreloadedAssets`: a page names the assets it preloads in a `Link` header too, so
/// the browser asks for them before it reads the HTML.
#[middleware]
pub async fn add_link_headers_for_preloaded_assets(request: Request, next: Next) -> laravel::Result<Response> {
    let mut response = next.run(request).await;

    if let Some(link) = vite::take_link_header().and_then(|link| HeaderValue::try_from(link).ok()) {
        response.headers_mut().append(header::LINK, link);
    }

    Ok(response)
}
