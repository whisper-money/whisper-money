//! What the public pages tell search engines and agents about themselves in their headers:
//! `ComparisonController::seoLinks()` and `respondWithMarkdown()`, which the documentation and the
//! marketing pages share.

use laravel::http::HeaderValue;
use laravel::prelude::*;

/// `seoLinks()`: the canonical, the page in each language, the English one as the default, and
/// its Markdown twin, as a `Link` header.
#[must_use]
pub fn links(canonical: &str, alternates: &[(String, String)], markdown_url: &str) -> String {
    let mut links = vec![format!("<{canonical}>; rel=\"canonical\"")];
    for (locale, url) in alternates {
        links.push(format!("<{url}>; rel=\"alternate\"; hreflang=\"{locale}\""));
    }
    let english = alternates
        .iter()
        .find(|(locale, _)| locale == "en")
        .map_or("", |(_, url)| url.as_str());
    links.push(format!("<{english}>; rel=\"alternate\"; hreflang=\"x-default\""));
    links.push(format!("<{markdown_url}>; rel=\"alternate\"; type=\"text/markdown\""));

    links.join(", ")
}

/// [`links`] for a marketing page: its alternates keyed by language, its twin at `{url}.md`.
#[must_use]
pub fn page_links(url: &str, alternates: &indexmap::IndexMap<String, String>) -> String {
    let alternates: Vec<(String, String)> = alternates
        .iter()
        .map(|(locale, url)| (locale.clone(), url.clone()))
        .collect();

    links(url, &alternates, &format!("{url}.md"))
}

/// Appends [`links`] to a page's response, next to the asset preloads already there.
///
/// # Errors
///
/// Fails when a URL can't be a header value.
pub fn with_links(mut response: Response, links: &str) -> laravel::Result<Response> {
    response.headers_mut().append("link", HeaderValue::from_str(links)?);
    Ok(response)
}

/// `respondWithMarkdown()`: Markdown with a canonical pointing at the page it mirrors.
///
/// # Errors
///
/// Fails when the canonical can't be a header value.
pub fn markdown_response(body: String, canonical: &str) -> laravel::Result<Response> {
    Ok(body
        .into_response()
        .with_header("content-type", HeaderValue::from_static("text/markdown; charset=UTF-8"))
        .with_header(
            "link",
            HeaderValue::from_str(&format!("<{canonical}>; rel=\"canonical\""))?,
        ))
}
