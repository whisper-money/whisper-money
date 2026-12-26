//! The public marketing pages: `App\Support\Marketing`. Their copy is written in PHP's
//! `MarketingContent`; Rust carries an export of it, `resources/marketing/content.json`, written by
//! `resources/marketing/export.php` and checked against PHP by
//! `tests/Feature/Parity/MarketingContentExportTest.php`.

pub mod agent_markdown;
pub mod comparison_pages;
pub mod integrations_page;
mod popular_banks;

pub use popular_banks::popular_banks;

use std::sync::LazyLock;

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Map, Value};

/// `MarketingContent`, as exported.
#[derive(Debug, Deserialize)]
pub struct Content {
    /// `LOCALES`: the languages the pages are published in.
    pub locales: Vec<String>,
    /// `BASE_PATHS`: the first path segment of a comparison page per language.
    pub base_paths: IndexMap<String, String>,
    /// `INTEGRATION_PATHS`: the integrations page's path per language.
    pub integration_paths: IndexMap<String, String>,
    /// `COUNTRIES`: the countries the bank connect flow offers, named in each language.
    pub countries: IndexMap<String, IndexMap<String, String>>,
    /// `WORLDWIDE`: the group of what is not tied to one country.
    pub worldwide: String,
    /// `WORLDWIDE_NAMES`.
    pub worldwide_names: IndexMap<String, String>,
    /// `API_PROVIDERS`: the apps that connect with a key the user creates.
    pub api_providers: IndexMap<String, ApiProvider>,
    labels: IndexMap<String, IndexMap<String, String>>,
    /// `comparisonPages()`: each page's copy per language and its testimonials.
    pub comparison_pages: IndexMap<String, Map<String, Value>>,
    landing: IndexMap<String, Landing>,
    integrations: IndexMap<String, Map<String, Value>>,
}

#[derive(Debug, Deserialize)]
pub struct ApiProvider {
    pub country: String,
    pub logo: Option<String>,
}

/// `landing()`: the product summary for agents.
#[derive(Debug, Deserialize)]
pub struct Landing {
    pub title: String,
    pub summary: String,
    pub sections: IndexMap<String, Vec<String>>,
}

static CONTENT: LazyLock<Content> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../resources/marketing/content.json")).expect("the marketing copy")
});

/// The copy.
#[must_use]
pub fn content() -> &'static Content {
    &CONTENT
}

impl Content {
    /// `labels($locale)`: the headings every comparison page shares, English unless Spanish.
    #[must_use]
    pub fn labels(&self, locale: &str) -> &IndexMap<String, String> {
        self.per_locale(&self.labels, locale)
    }

    /// `landing($locale)`.
    #[must_use]
    pub fn landing(&self, locale: &str) -> &Landing {
        self.per_locale(&self.landing, locale)
    }

    /// `integrations($locale)`: the integrations page's copy, its figures still placeholders.
    #[must_use]
    pub fn integrations(&self, locale: &str) -> &Map<String, Value> {
        self.per_locale(&self.integrations, locale)
    }

    /// `$locale` when the pages are published in it, else English.
    #[must_use]
    pub fn published_locale<'locale>(&self, locale: &'locale str) -> &'locale str {
        if self.locales.iter().any(|published| published == locale) {
            locale
        } else {
            "en"
        }
    }

    /// PHP writes these as `$locale === 'es' ? [...] : [...]`: anything but Spanish is English.
    fn per_locale<'content, T>(&self, copies: &'content IndexMap<String, T>, locale: &str) -> &'content T {
        let locale = if locale == "es" { "es" } else { "en" };
        &copies[locale]
    }
}

/// A string field of the copy, empty when it is missing.
#[must_use]
pub fn text<'value>(copy: &'value Map<String, Value>, key: &str) -> &'value str {
    copy.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A list field of the copy, empty when it is missing.
#[must_use]
pub fn list<'value>(copy: &'value Map<String, Value>, key: &str) -> &'value [Value] {
    copy.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}
