//! The public marketing pages, one URL per language, each with a Markdown twin for agents:
//! `ComparisonController`, `IntegrationsController` and `AgentDocsController`.
//!
//! The language is the URL's, not the visitor's, so the page a crawler indexes is the page it was
//! served.

use laravel::http::HeaderValue;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::config::registration::Registration;
use crate::http::middleware::pin_language;
use crate::http::seo;
use crate::services::documentation::Config;
use crate::services::marketing::{agent_markdown, comparison_pages, content, integrations_page};

// @parity route:GET /compare/{slug}
// @parity route:GET /compare/{slug}.md
pub async fn compare(Params(path): Params<String>) -> laravel::Result<Response> {
    comparison("en", &path).await
}

// @parity route:GET /comparativa/{slug}
// @parity route:GET /comparativa/{slug}.md
pub async fn comparativa(Params(path): Params<String>) -> laravel::Result<Response> {
    comparison("es", &path).await
}

// @parity route:GET /integrations
pub async fn integrations() -> laravel::Result<Response> {
    integrations_page("en").await
}

pub async fn integraciones() -> laravel::Result<Response> {
    integrations_page("es").await
}

// @parity route:GET /integrations.md
pub async fn integrations_markdown() -> laravel::Result<Response> {
    integrations_page_markdown("en").await
}

pub async fn integraciones_markdown() -> laravel::Result<Response> {
    integrations_page_markdown("es").await
}

// @parity route:GET /index.md
pub async fn landing_markdown() -> laravel::Result<Response> {
    landing("en").await
}

// @parity route:GET /index.es.md
pub async fn landing_markdown_es() -> laravel::Result<Response> {
    landing("es").await
}

/// `AgentDocsController::llms()`.
// @parity route:GET /llms.txt
pub async fn llms() -> laravel::Result<Response> {
    let root = crate::http::app_url("").await?;
    let documentation = Config::load().await?;

    Ok(agent_markdown::llms(&root, &documentation.root)
        .into_response()
        .with_header("content-type", HeaderValue::from_static("text/plain; charset=UTF-8")))
}

/// `ComparisonController::show()` and `markdown()`, told apart by the `.md` suffix.
// @parity inertia:comparison
async fn comparison(locale: &str, path: &str) -> laravel::Result<Response> {
    let Some((slug, markdown)) = comparison_pages::route_slug(locale, path) else {
        laravel::abort!(404);
    };
    let Some(page) = comparison_pages::find(locale, slug) else {
        laravel::abort!(404);
    };
    let root = crate::http::app_url("").await?;
    let url = comparison_pages::url(locale, slug, &root);
    if markdown {
        return seo::markdown_response(agent_markdown::comparison(&page, locale), &url);
    }
    pin_language(locale)?;

    let key = page
        .get("key")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let alternates = comparison_pages::alternates(&key, &root);
    let response = inertia::render(
        "comparison",
        props! {
            page => page,
            labels => content().labels(locale),
            pageLocale => locale,
            alternates => &alternates,
            canRegister => Registration::current().await?.enabled,
        },
    )
    .into_response();
    let alternates: Vec<(String, String)> = alternates.into_iter().collect();

    seo::with_links(response, &seo::links(&url, &alternates, &format!("{url}.md")))
}

/// `IntegrationsController::show()`.
// @parity inertia:integrations
async fn integrations_page(locale: &str) -> laravel::Result<Response> {
    pin_language(locale)?;
    let root = crate::http::app_url("").await?;
    let alternates = integrations_page::alternates(&root);
    let url = integrations_page::url(locale, &root);
    let response = inertia::render(
        "integrations",
        props! {
            content => integrations_page::content_for(locale),
            countries => integrations_page::countries(locale),
            labels => integrations_page::labels(locale),
            pageLocale => locale,
            alternates => &alternates,
            canRegister => Registration::current().await?.enabled,
        },
    )
    .into_response();
    let alternates: Vec<(String, String)> = alternates.into_iter().collect();

    seo::with_links(response, &seo::links(&url, &alternates, &format!("{url}.md")))
}

/// `IntegrationsController::markdown()`.
async fn integrations_page_markdown(locale: &str) -> laravel::Result<Response> {
    let root = crate::http::app_url("").await?;

    seo::markdown_response(
        agent_markdown::integrations(locale),
        &integrations_page::url(locale, &root),
    )
}

/// `AgentDocsController::landing()`: the product summary, canonical to the landing page in its
/// language.
async fn landing(locale: &str) -> laravel::Result<Response> {
    let root = crate::http::app_url("").await?;
    let canonical = if locale == "en" {
        format!("{root}/")
    } else {
        format!("{root}/?lang={locale}")
    };

    seo::markdown_response(agent_markdown::landing(locale, &root), &canonical)
}
