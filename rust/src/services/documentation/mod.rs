//! The public product documentation: `App\Support\Documentation` and `config/documentation.php`.
//!
//! The pages, their order and their nesting all come from the file layout under
//! `resources/docs/documentation` ([`Tree`]), each page is turned into the HTML the page renders and
//! the Markdown agents read ([`markdown`]), and [`index`] writes the Markdown index of them all.

pub mod api_reference;
pub mod index;
pub mod markdown;
mod tree;

use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;

pub use tree::{Node, Page, Section, Tree, metadata};

use crate::parity;

/// `documentation.default`: the page `/documentation` shows.
// @parity config:documentation.default
pub const DEFAULT_PAGE: &str = "getting-started";

/// `documentation.fallback_locale`: the language every page is written in, and the one a page
/// falls back to in a language it lacks.
// @parity config:documentation.fallback_locale
pub const FALLBACK_LOCALE: &str = "en";

/// `documentation.locales`: the languages the documentation is offered in, with their names.
// @parity config:documentation.locales
pub const LOCALES: [(&str, &str); 2] = [("en", "English"), ("es", "Español")];

/// `documentation.toc.placeholder`: where a page asks for its contents, which the page draws
/// itself rather than the Markdown.
// @parity config:documentation.toc.placeholder
pub const TOC_PLACEHOLDER: &str = "{{TOC}}";

/// What a request reads from `config/documentation.php` that a PHP test may change.
#[derive(Clone, Debug)]
pub struct Config {
    /// `documentation.root`: where the pages live.
    pub root: PathBuf,
    /// `documentation.toc.levels`: the heading levels that make up a page's contents, sorted.
    pub levels: Vec<usize>,
}

impl Config {
    /// The configuration, with a PHP test's overrides when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn load() -> laravel::Result<Self> {
        // @parity config:documentation.root
        let root: String = parity::config("documentation.root", || {
            laravel::config()
                .app
                .base_path
                .join("resources/docs/documentation")
                .to_string_lossy()
                .into_owned()
        })
        .await?;
        // @parity config:documentation.toc.levels
        let levels: serde_json::Value =
            parity::config("documentation.toc.levels", || serde_json::json!([2, 3])).await?;

        Ok(Self {
            root: PathBuf::from(root),
            levels: toc_levels(&levels),
        })
    }
}

/// `DocumentationController::tocLevels()`: the configured levels as whole numbers from 1 to 6,
/// once each and in order, or 2 and 3 when the setting is not a list.
fn toc_levels(levels: &serde_json::Value) -> Vec<usize> {
    let values: Vec<&serde_json::Value> = match levels {
        serde_json::Value::Array(levels) => levels.iter().collect(),
        serde_json::Value::Object(levels) => levels.values().collect(),
        _ => return vec![2, 3],
    };
    let mut levels: Vec<usize> = values
        .into_iter()
        .filter_map(|level| match level {
            serde_json::Value::Number(number) => number.as_i64().or_else(|| number.as_f64().map(|level| level as i64)),
            serde_json::Value::String(text) => text.trim().parse().ok(),
            serde_json::Value::Bool(flag) => Some(i64::from(*flag)),
            _ => None,
        })
        .filter(|level| (1..=6).contains(level))
        .map(|level| level as usize)
        .collect();
    levels.sort_unstable();
    levels.dedup();
    levels
}

/// `DocumentationController::locale()`: the request's language when the documentation is offered
/// in it, else the fallback.
#[must_use]
pub fn locale(language: &str) -> &'static str {
    LOCALES
        .iter()
        .find(|(locale, _)| *locale == language)
        .map_or(FALLBACK_LOCALE, |(locale, _)| locale)
}

/// The slugs the routes accept: `->where('slug', '[A-Za-z0-9_/-]+')`.
static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_/-]+$").expect("valid"));

/// The page a path under `/documentation/` names, and whether it asks for its Markdown, as PHP's
/// `documentation/{slug}.md` and `documentation/{slug}` routes match it, a trailing slash trimmed;
/// `None` when neither does.
#[must_use]
pub fn route_slug(path: &str) -> Option<(&str, bool)> {
    let path = path.trim_end_matches('/');
    if let Some(slug) = path.strip_suffix(".md").filter(|slug| SLUG.is_match(slug)) {
        return Some((slug, true));
    }

    SLUG.is_match(path).then_some((path, false))
}

/// `route('documentation.show' | 'documentation.markdown', ['slug' => $slug, 'lang' => $locale], false)`.
#[must_use]
pub fn page_path(slug: &str, locale: &str, markdown: bool) -> String {
    let suffix = if markdown { ".md" } else { "" };
    format!("/documentation/{slug}{suffix}?lang={locale}")
}

/// [`page_path`], absolute on `root`.
#[must_use]
pub fn page_url(slug: &str, locale: &str, markdown: bool, root: &str) -> String {
    format!("{}{}", root.trim_end_matches('/'), page_path(slug, locale, markdown))
}

/// `route('documentation.index.markdown', ['lang' => $locale])`.
#[must_use]
pub fn index_url(locale: &str, root: &str) -> String {
    format!("{}/documentation.md?lang={locale}", root.trim_end_matches('/'))
}
