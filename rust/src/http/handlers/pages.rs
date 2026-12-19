use laravel::http::HeaderValue;
use laravel::inertia::{self, Page};
use laravel::prelude::*;

// @parity inertia:privacy
pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}

// @parity inertia:terms
pub async fn terms() -> Page {
    inertia::render("terms", ())
}

/// `RobotsController`: the private parts of the app kept out of search engines, and the sitemap.
// @parity route:GET /robots.txt
pub async fn robots() -> laravel::Result<Response> {
    let base_url: String = crate::parity::config("app.url", || laravel::config().app.url.clone()).await?;
    let body = format!(
        "User-agent: *\nDisallow: /api/\nDisallow: /dashboard\nDisallow: /transactions\nDisallow: /settings\n\nSitemap: {base_url}/sitemap.xml\n"
    );

    Ok(body
        .into_response()
        .with_header("content-type", HeaderValue::from_static("text/plain; charset=utf-8")))
}
