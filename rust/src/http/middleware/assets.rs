use laravel::http::{HeaderValue, Next, header, middleware};
use laravel::prelude::*;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

/// Gzips what nginx's `gzip_types` do for PHP: text, so not the pictures (the default), nor the fonts,
/// videos and downloads, which are already compressed.
#[must_use]
pub fn gzip() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new().compress_when(
        DefaultPredicate::new()
            .and(NotForContentType::const_new("font/"))
            .and(NotForContentType::const_new("video/"))
            .and(NotForContentType::const_new("application/zip"))
            .and(NotForContentType::const_new("application/vnd.")),
    )
}

/// Where Vite writes the files it fingerprints; the manifest is one level up.
const FINGERPRINTED: &str = "/build/assets/";

/// A changed file gets a new name, so the old one can be cached for good
/// (`docker/nginx/nginx.conf` does it for the PHP app).
#[middleware]
pub async fn cache_fingerprinted_assets(request: Request, next: Next) -> laravel::Result<Response> {
    let fingerprinted = request.path().starts_with(FINGERPRINTED);
    let mut response = next.run(request).await;
    if fingerprinted && (response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED) {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }

    Ok(response)
}

/// Symfony's default for a response without a caching header: the browser asks again each time and no
/// proxy keeps it. Permanent redirects have none, as in PHP, nor do the files of `public/`, which have
/// validators; a handler that sends one must set its own `Cache-Control`.
#[middleware]
pub async fn default_cache_control(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let is_permanent_redirect = matches!(response.status().as_u16(), 301 | 308);
    let headers = response.headers_mut();
    if !is_permanent_redirect
        && ![header::CACHE_CONTROL, header::ETAG, header::LAST_MODIFIED]
            .iter()
            .any(|name| headers.contains_key(name))
    {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, private"));
    }

    response
}
