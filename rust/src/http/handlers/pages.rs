use laravel::http::HeaderValue;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::config::registration::Registration;
use crate::config::services::Services;
use crate::http::middleware::current_language;
use crate::services::marketing::{comparison_pages, integrations_page, popular_banks};

/// The landing page, in the visitor's language.
pub async fn home() -> laravel::Result<Page> {
    let language = current_language();
    let root = crate::http::app_url("").await?;

    Ok(inertia::render(
        "welcome",
        props! {
            canRegister => Registration::current().await?.enabled,
            popularBanks => popular_banks().await?,
            comparisonLinks => comparison_pages::index(&language, &root),
            integrationsLink => integrations_page::link(&language, &root),
            language => language,
        },
    ))
}

/// The live design system: public, but kept out of search engines.
pub async fn design_system() -> Response {
    inertia::render("design-system", ())
        .into_response()
        .with_header("x-robots-tag", HeaderValue::from_static("noindex, nofollow"))
}

/// The app shell the service worker keeps, asked for without cookies so that nothing of the user is in
/// it, and answers with when the server is out of reach. Drawn on the device: it turns into the view
/// that was asked for.
pub async fn offline() -> Response {
    inertia::render("offline", ())
        .without_ssr()
        .into_response()
        .with_header("x-robots-tag", HeaderValue::from_static("noindex, nofollow"))
}

/// The domain ownership check of the ChatGPT app directory: the bare token, or a `404` without one,
/// since the verifier would read an empty body as a token that doesn't match.
pub async fn openai_apps_challenge() -> laravel::Result<Response> {
    let token = Services::current().await?.openai_apps_challenge.unwrap_or_default();
    if token.is_empty() {
        laravel::abort!(404);
    }

    Ok(token
        .into_response()
        .with_header("content-type", HeaderValue::from_static("text/plain; charset=UTF-8")))
}

pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}

pub async fn terms() -> Page {
    inertia::render("terms", ())
}

/// The private parts of the app kept out of search engines, and the sitemap.
pub async fn robots() -> laravel::Result<Response> {
    let base_url: String = crate::parity::config("app.url", || laravel::config().app.url.clone()).await?;
    let body = format!(
        "User-agent: *\nDisallow: /api/\nDisallow: /dashboard\nDisallow: /transactions\nDisallow: /settings\n\nSitemap: {base_url}/sitemap.xml\n"
    );

    Ok(body
        .into_response()
        .with_header("content-type", HeaderValue::from_static("text/plain; charset=utf-8")))
}
