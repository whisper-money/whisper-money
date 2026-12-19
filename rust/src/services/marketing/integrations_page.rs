//! `IntegrationsPage`: what a visitor can connect, before registering, one page per language.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::content;
use crate::support::money::number_format;

/// `CATALOGUE`: the banks per country, committed and refreshed by `banks:sync-institutions`.
const CATALOGUE: &str = "resources/data/bank-institutions.json";

/// The chrome labels the page uses, of the ones the comparison pages share.
const LABELS: [&str; 4] = ["cta", "pricing", "back", "other_language"];

/// A group of [`countries`].
#[derive(Clone, Debug, Serialize)]
pub struct Country {
    pub code: String,
    pub name: String,
    pub entries: Vec<Entry>,
}

/// A bank or an app in a [`Country`]; `key` marks one connected with a key the user creates.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub name: String,
    pub logo: Option<String>,
    pub key: bool,
}

/// [`link`].
#[derive(Clone, Debug, Serialize)]
pub struct Link {
    pub heading: String,
    pub path: String,
    pub url: String,
}

#[derive(Deserialize)]
struct Catalogue {
    countries: Option<IndexMap<String, Vec<Bank>>>,
}

#[derive(Deserialize)]
struct Bank {
    name: String,
    logo: Option<String>,
}

/// `content($locale)`: the copy with the catalogue's own figures in place of `:count` and
/// `:countries`, in the copy's top-level strings.
#[must_use]
pub fn content_for(locale: &str) -> Map<String, Value> {
    let groups = countries(locale);
    let worldwide = &content().worldwide;
    let total = groups.iter().map(|group| group.entries.len()).sum();
    let country_count = groups.iter().filter(|group| &group.code != worldwide).count();
    let total = format_count(total, locale);
    let country_count = country_count.to_string();

    content()
        .integrations(locale)
        .iter()
        .map(|(key, value)| {
            let value = match value {
                // `strtr()` tries the longer placeholder first.
                Value::String(text) => {
                    Value::String(text.replace(":countries", &country_count).replace(":count", &total))
                }
                other => other.clone(),
            };
            (key.clone(), value)
        })
        .collect()
}

/// `countries($locale)`: everything connectable grouped by country, the worldwide group first, the
/// apps before the banks.
#[must_use]
pub fn countries(locale: &str) -> Vec<Country> {
    let copy = content();
    let catalogue = catalogue();
    let codes = std::iter::once(&copy.worldwide).chain(copy.countries.keys());

    codes
        .filter_map(|code| {
            let apps = copy
                .api_providers
                .iter()
                .filter(|(_, app)| &app.country == code)
                .map(|(name, app)| Entry {
                    name: name.clone(),
                    logo: app.logo.clone(),
                    key: true,
                });
            let banks = catalogue.get(code).into_iter().flatten().map(|bank| Entry {
                name: bank.name.clone(),
                logo: bank.logo.clone(),
                key: false,
            });
            let entries: Vec<Entry> = apps.chain(banks).collect();

            (!entries.is_empty()).then(|| Country {
                code: code.clone(),
                name: country_name(code, locale),
                entries,
            })
        })
        .collect()
}

/// `labels($locale)`.
#[must_use]
pub fn labels(locale: &str) -> IndexMap<String, String> {
    content()
        .labels(locale)
        .iter()
        .filter(|(key, _)| LABELS.contains(&key.as_str()))
        .map(|(key, label)| (key.clone(), label.clone()))
        .collect()
}

/// `path($locale)`, without a leading slash.
#[must_use]
pub fn path(locale: &str) -> &'static str {
    let paths = &content().integration_paths;
    paths.get(locale).or_else(|| paths.get("en")).map_or("", String::as_str)
}

/// `url($locale)`: on `root`, `config('app.url')`.
#[must_use]
pub fn url(locale: &str, root: &str) -> String {
    format!("{}/{}", root.trim_end_matches('/'), path(locale))
}

/// `alternates()`: the page in every language.
#[must_use]
pub fn alternates(root: &str) -> IndexMap<String, String> {
    content()
        .locales
        .iter()
        .map(|locale| (locale.clone(), url(locale, root)))
        .collect()
}

/// `link($locale)`: heading and address in a language, English for one the page lacks.
#[must_use]
pub fn link(locale: &str, root: &str) -> Link {
    let locale = content().published_locale(locale);

    Link {
        heading: super::text(&content_for(locale), "heading").to_owned(),
        path: format!("/{}", path(locale)),
        url: url(locale, root),
    }
}

/// `formatCount()`: `2,223` in English, `2.223` in Spanish.
#[must_use]
pub fn format_count(count: usize, locale: &str) -> String {
    #[allow(clippy::cast_precision_loss, reason = "a count of banks")]
    let english = number_format(count as f64, 0);
    if locale == "en" {
        english
    } else {
        english.replace(',', ".")
    }
}

fn country_name(code: &str, locale: &str) -> String {
    let copy = content();
    let names = if code == copy.worldwide {
        &copy.worldwide_names
    } else {
        copy.countries.get(code).unwrap_or(&copy.worldwide_names)
    };

    names
        .get(locale)
        .or_else(|| names.get("en"))
        .cloned()
        .unwrap_or_default()
}

/// The committed catalogue by country; none, rather than a failing page, when it can't be read.
fn catalogue() -> IndexMap<String, Vec<Bank>> {
    std::fs::read_to_string(laravel::config().app.base_path.join(CATALOGUE))
        .ok()
        .and_then(|json| serde_json::from_str::<Catalogue>(&json).ok())
        .and_then(|catalogue| catalogue.countries)
        .unwrap_or_default()
}
