//! `ComparisonPages`: the comparison landings, one URL per language tied together with hreflang.

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{content, text};

/// `find($locale, $slug)`: the page's key, and the page in this language with its key and its
/// testimonials quoted in it, or `None` when the slug is not one of ours.
#[must_use]
pub fn find(locale: &str, slug: &str) -> Option<(&'static str, Map<String, Value>)> {
    content().comparison_pages.iter().find_map(|(key, page)| {
        let copy = page.get(locale)?.as_object()?;
        if copy.get("slug").and_then(Value::as_str) != Some(slug) {
            return None;
        }
        let mut found = copy.clone();
        found.insert("key".to_owned(), Value::String(key.clone()));
        found.insert("testimonials".to_owned(), Value::Array(testimonials(page, locale)));
        Some((key.as_str(), found))
    })
}

/// `path($locale, $slug)`, without a leading slash.
#[must_use]
pub fn path(locale: &str, slug: &str) -> String {
    let base = content().base_paths.get(locale).map_or("", String::as_str);
    format!("{base}/{slug}")
}

/// `url($locale, $slug)`: on `root`, `config('app.url')`.
#[must_use]
pub fn url(locale: &str, slug: &str, root: &str) -> String {
    format!("{}/{}", root.trim_end_matches('/'), path(locale, slug))
}

/// `alternates($key)`: the page in every language, keyed by language.
#[must_use]
pub fn alternates(key: &str, root: &str) -> IndexMap<String, String> {
    let Some(page) = content().comparison_pages.get(key) else {
        return IndexMap::new();
    };

    content()
        .locales
        .iter()
        .map(|locale| {
            let slug = page
                .get(locale)
                .and_then(|copy| copy.get("slug"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            (locale.clone(), url(locale, slug, root))
        })
        .collect()
}

/// An entry of [`index`].
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub key: String,
    pub slug: String,
    pub heading: String,
    pub path: String,
    pub url: String,
}

/// `index($locale)`: every page in a language as heading and URL, English for a language the
/// pages are not published in.
#[must_use]
pub fn index(locale: &str, root: &str) -> Vec<Entry> {
    let locale = content().published_locale(locale);

    content()
        .comparison_pages
        .iter()
        .filter_map(|(key, page)| {
            let copy = page.get(locale)?.as_object()?;
            let slug = text(copy, "slug").to_owned();
            Some(Entry {
                key: key.clone(),
                heading: text(copy, "heading").to_owned(),
                path: format!("/{}", path(locale, &slug)),
                url: url(locale, &slug, root),
                slug,
            })
        })
        .collect()
}

/// The page's testimonials with each quote in one language.
fn testimonials(page: &Map<String, Value>, locale: &str) -> Vec<Value> {
    page.get("testimonials")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|testimonial| {
            let mut quoted = testimonial.clone();
            let text = testimonial
                .get("text")
                .and_then(|text| text.get(locale))
                .cloned()
                .unwrap_or(Value::Null);
            quoted.insert("text".to_owned(), text);
            Value::Object(quoted)
        })
        .collect()
}

/// The page a path under a language's base path names, and whether it asks for its Markdown, as
/// the routes constrained to [`slugs`] match it, a trailing slash trimmed; `None` when neither does.
#[must_use]
pub fn route_slug<'path>(locale: &str, path: &'path str) -> Option<(&'path str, bool)> {
    let path = path.trim_end_matches('/');
    let published = |slug: &str| slugs(locale).any(|published| published == slug);
    if let Some(slug) = path.strip_suffix(".md").filter(|slug| published(slug)) {
        return Some((slug, true));
    }

    published(path).then_some((path, false))
}

/// `slugs($locale)`: the pages published in a language.
pub fn slugs(locale: &str) -> impl Iterator<Item = &'static str> {
    content()
        .comparison_pages
        .values()
        .filter_map(move |page| page.get(locale)?.get("slug")?.as_str())
}
