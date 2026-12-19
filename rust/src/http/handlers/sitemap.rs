//! `SitemapController`: every public page, in every language it is published in, for crawlers.

use laravel::http::HeaderValue;
use laravel::prelude::*;
use std::fmt::Write;

use crate::models::php_date;
use crate::services::documentation::{self, Config, Tree, page_url};
use crate::services::marketing::{comparison_pages, content, integrations_page};

struct Url {
    loc: String,
    changefreq: &'static str,
    priority: &'static str,
    alternates: Vec<(String, String)>,
}

impl Url {
    fn new(loc: String, changefreq: &'static str, priority: &'static str) -> Self {
        Self {
            loc,
            changefreq,
            priority,
            alternates: Vec::new(),
        }
    }
}

// @parity route:GET /sitemap.xml
pub async fn index() -> laravel::Result<Response> {
    let base_url: String = crate::parity::config("app.url", || laravel::config().app.url.clone()).await?;
    let base_url = base_url.trim_end_matches('/');
    let documentation = Config::load().await?;

    let mut urls = vec![
        Url::new(base_url.to_owned(), "weekly", "1.0"),
        Url::new(format!("{base_url}/privacy"), "monthly", "0.5"),
        Url::new(format!("{base_url}/terms"), "monthly", "0.5"),
        Url::new(format!("{base_url}/llms.txt"), "weekly", "0.3"),
    ];
    urls.extend(integration_urls(base_url));
    urls.extend(comparison_urls(base_url));
    urls.extend(documentation_urls(base_url, &documentation.root));

    Ok(render(&urls)
        .into_response()
        .with_header("content-type", HeaderValue::from_static("application/xml")))
}

/// The integrations page in every language, each carrying the others; the Markdown twins are not
/// canonical, so they stay out.
fn integration_urls(base_url: &str) -> Vec<Url> {
    let alternates: Vec<(String, String)> = integrations_page::alternates(base_url).into_iter().collect();

    alternates
        .iter()
        .map(|(_, url)| Url {
            alternates: alternates.clone(),
            ..Url::new(url.clone(), "monthly", "0.8")
        })
        .collect()
}

/// Every comparison page in every language, each carrying the others.
fn comparison_urls(base_url: &str) -> Vec<Url> {
    content()
        .locales
        .iter()
        .flat_map(|locale| comparison_pages::index(locale, base_url))
        .map(|page| Url {
            alternates: comparison_pages::alternates(&page.key, base_url).into_iter().collect(),
            ..Url::new(page.url, "monthly", "0.8")
        })
        .collect()
}

/// Every documentation page in every language it is written in; an untranslated page once, in its
/// own language.
fn documentation_urls(base_url: &str, root: &std::path::Path) -> Vec<Url> {
    let mut urls = Vec::new();
    for (locale, _) in documentation::LOCALES {
        for page in Tree::read(root, locale).pages() {
            if !page.locales.iter().any(|written| written == locale) {
                continue;
            }
            urls.push(Url {
                alternates: page
                    .locales
                    .iter()
                    .map(|alternate| (alternate.clone(), page_url(&page.slug, alternate, false, base_url)))
                    .collect(),
                ..Url::new(page_url(&page.slug, locale, false, base_url), "monthly", "0.6")
            });
        }
    }
    urls
}

fn render(urls: &[Url]) -> String {
    let lastmod = php_date::iso8601(laravel::now().timestamp());
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(
        "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n",
    );
    for url in urls {
        xml.push_str("  <url>\n");
        let _ = writeln!(xml, "    <loc>{}</loc>", url.loc);
        let _ = writeln!(xml, "    <lastmod>{lastmod}</lastmod>");
        let _ = writeln!(xml, "    <changefreq>{}</changefreq>", url.changefreq);
        let _ = writeln!(xml, "    <priority>{}</priority>", url.priority);
        for (locale, href) in &url.alternates {
            let _ = writeln!(
                xml,
                "    <xhtml:link rel=\"alternate\" hreflang=\"{locale}\" href=\"{href}\"/>"
            );
        }
        xml.push_str("  </url>\n");
    }
    xml.push_str("</urlset>");
    xml
}
