//! `DocumentationController`: the public product documentation, each page as HTML for people and,
//! at the same URL with a `.md` suffix, as Markdown for agents.

use std::sync::LazyLock;

use laravel::http::HeaderValue;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use regex::Regex;
use serde_json::{Value, json};

use crate::http::middleware::current_language;
use crate::services::documentation::{self, Config, LOCALES, Node, Page, Tree, index, markdown};

/// Pages that used to have a slug of their own and now live under another page.
const MOVED_SLUGS: [(&str, &str); 1] = [("imports", "transactions/import")];

/// The slugs the routes accept: `->where('slug', '[A-Za-z0-9_/-]+')`.
static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_/-]+$").expect("valid"));

// @parity route:GET /documentation
pub async fn index() -> laravel::Result<Response> {
    show(None).await
}

// @parity route:GET /documentation.md
pub async fn index_markdown() -> laravel::Result<Response> {
    markdown(None).await
}

/// The page a path under `/documentation/` names, and whether it asks for its Markdown, as PHP's
/// `documentation/{slug}.md` and `documentation/{slug}` routes match it, a trailing slash trimmed;
/// `None` when neither does.
#[must_use]
pub fn documentation_slug(path: &str) -> Option<(&str, bool)> {
    let path = path.trim_end_matches('/');
    if let Some(slug) = path.strip_suffix(".md").filter(|slug| SLUG.is_match(slug)) {
        return Some((slug, true));
    }

    SLUG.is_match(path).then_some((path, false))
}

/// `/documentation/{slug}` and `/documentation/{slug}.md`, told apart by the suffix.
// @parity route:GET /documentation/{slug}
// @parity route:GET /documentation/{slug}.md
pub async fn page(Params(path): Params<String>) -> laravel::Result<Response> {
    if path.trim_end_matches('/').is_empty() {
        return show(None).await;
    }
    match documentation_slug(&path) {
        Some((slug, true)) => markdown(Some(slug)).await,
        Some((slug, false)) => show(Some(slug)).await,
        None => laravel::abort!(404),
    }
}

// @parity inertia:documentation/show
async fn show(slug: Option<&str>) -> laravel::Result<Response> {
    let locale = documentation::locale(&current_language());
    let root = crate::http::app_url("").await?;
    if let Some(moved) = moved(slug, locale, false, &root) {
        return Ok(moved);
    }
    let config = Config::load().await?;
    let tree = Tree::read(&config.root, locale);
    let page = find(&tree, slug)?;
    let base = laravel::config().app.base_path.clone();
    let rendered = markdown::render(
        &std::fs::read_to_string(&page.file)?,
        &config.levels,
        &base.join("public"),
        &base.join("resources/docs/diagrams"),
    );
    let content_locale = if page.locales.iter().any(|written| written == locale) {
        locale
    } else {
        documentation::FALLBACK_LOCALE
    };

    let mut response = inertia::render(
        "documentation/show",
        props! {
            document => json!({
                "slug": page.slug,
                "locale": content_locale,
                "title": page.title,
                "description": page.description,
                "html": rendered.html,
                "headings": rendered.headings,
                "markdownUrl": page_path(&page.slug, locale, true),
            }),
            navigation => navigation(tree.nodes(), &page.slug, locale),
            searchIndex => search_index(&tree, locale, &config.levels)?,
            neighbours => neighbours(&tree, &page.slug, locale),
            languages => languages(&page.slug, locale),
        },
    )
    .into_response();

    // A page not translated into this language is the English one: that is its canonical, and it
    // has no alternate in a language it lacks.
    let alternates: Vec<(String, String)> = LOCALES
        .iter()
        .filter(|(written, _)| page.locales.iter().any(|locale| locale == written))
        .map(|(written, _)| ((*written).to_owned(), page_url(&page.slug, written, false, &root)))
        .collect();
    let link = seo_links(
        &page_url(&page.slug, content_locale, false, &root),
        &alternates,
        &page_url(&page.slug, locale, true, &root),
    );
    response.headers_mut().append("link", HeaderValue::from_str(&link)?);

    Ok(response)
}

/// The documentation as Markdown: without a slug the index of every page there is, with one that
/// page, ending with the pages nested under it and a link back to the index.
async fn markdown(slug: Option<&str>) -> laravel::Result<Response> {
    let locale = documentation::locale(&current_language());
    let root = crate::http::app_url("").await?;
    if let Some(moved) = moved(slug, locale, true, &root) {
        return Ok(moved);
    }
    let config = Config::load().await?;
    let tree = Tree::read(&config.root, locale);

    let Some(slug) = slug else {
        return markdown_response(index::markdown(&tree, locale, &root), &index::index_url(locale, &root));
    };
    let page = find(&tree, Some(slug))?;
    let body =
        markdown::for_agents(&std::fs::read_to_string(&page.file)?, &root) + &index::footer(page, locale, &root)?;

    markdown_response(body, &page_url(&page.slug, locale, false, &root))
}

/// `ComparisonController::respondWithMarkdown()`: the Markdown, with a canonical pointing at the
/// page it mirrors.
fn markdown_response(body: String, canonical: &str) -> laravel::Result<Response> {
    Ok(body
        .into_response()
        .with_header("content-type", HeaderValue::from_static("text/markdown; charset=UTF-8"))
        .with_header(
            "link",
            HeaderValue::from_str(&format!("<{canonical}>; rel=\"canonical\""))?,
        ))
}

/// `ComparisonController::seoLinks()`: the canonical, the other languages of the page, the English
/// one as the default, and the Markdown twin.
fn seo_links(canonical: &str, alternates: &[(String, String)], markdown_url: &str) -> String {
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

/// Where a page that used to answer to this slug went, when it went anywhere.
fn moved(slug: Option<&str>, locale: &str, markdown: bool, root: &str) -> Option<Response> {
    let (_, moved) = MOVED_SLUGS.iter().find(|(old, _)| Some(*old) == slug)?;

    Some(
        Redirect::to(page_url(moved, locale, markdown, root))
            .permanent()
            .into_response(),
    )
}

fn find<'tree>(tree: &'tree Tree, slug: Option<&str>) -> laravel::Result<&'tree Page> {
    match tree.find(slug.unwrap_or(documentation::DEFAULT_PAGE)) {
        Some(page) => Ok(page),
        None => laravel::abort!(404),
    }
}

/// `route('documentation.show' | 'documentation.markdown', …, false)`.
fn page_path(slug: &str, locale: &str, markdown: bool) -> String {
    let suffix = if markdown { ".md" } else { "" };
    format!("/documentation/{slug}{suffix}?lang={locale}")
}

fn page_url(slug: &str, locale: &str, markdown: bool, root: &str) -> String {
    format!("{}{}", root.trim_end_matches('/'), page_path(slug, locale, markdown))
}

/// The sidebar: sections, their pages and the pages nested under a page, with the branch holding
/// the page being read expanded.
fn navigation(nodes: &[Node], active_slug: &str, locale: &str) -> Vec<Value> {
    nodes
        .iter()
        .map(|node| {
            let children = navigation(node.children(), active_slug, locale);
            let has_active_child = children
                .iter()
                .any(|child| child["active"] == true || child["expanded"] == true);
            match node {
                Node::Section(section) => json!({
                    "type": "section",
                    "key": format!("section-{}", section.id),
                    "title": section.title,
                    "active": false,
                    "expanded": has_active_child,
                    "children": children,
                }),
                Node::Page(page) => {
                    let active = page.slug == active_slug;
                    json!({
                        "type": "page",
                        "key": format!("page-{}", page.slug),
                        "slug": page.slug,
                        "title": page.title,
                        "url": page_path(&page.slug, locale, false),
                        "active": active,
                        "expanded": active || has_active_child,
                        "children": children,
                    })
                }
            }
        })
        .collect()
}

/// Every page and every section heading in one list, so the search box answers without a round
/// trip.
fn search_index(tree: &Tree, locale: &str, levels: &[usize]) -> laravel::Result<Vec<Value>> {
    tree.pages()
        .iter()
        .map(|page| {
            let headings: Vec<Value> = markdown::headings(&std::fs::read_to_string(&page.file)?, levels)
                .into_iter()
                .map(|heading| json!({"title": heading.title, "id": heading.id}))
                .collect();
            Ok(json!({
                "slug": page.slug,
                "title": page.title,
                "url": page_path(&page.slug, locale, false),
                "headings": headings,
            }))
        })
        .collect()
}

fn neighbours(tree: &Tree, active_slug: &str, locale: &str) -> Value {
    let pages = tree.pages();
    let position = pages.iter().position(|page| page.slug == active_slug);
    let neighbour = |page: Option<&Page>| {
        page.map_or(
            Value::Null,
            |page| json!({"title": page.title, "url": page_path(&page.slug, locale, false)}),
        )
    };

    json!({
        "previous": neighbour(position.and_then(|at| at.checked_sub(1)).and_then(|at| pages.get(at))),
        "next": neighbour(position.and_then(|at| pages.get(at + 1))),
    })
}

fn languages(slug: &str, active_locale: &str) -> Vec<Value> {
    LOCALES
        .iter()
        .map(|(locale, label)| {
            json!({
                "locale": locale,
                "label": label,
                "url": page_path(slug, locale, false),
                "active": *locale == active_locale,
            })
        })
        .collect()
}
