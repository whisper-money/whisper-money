//! `AgentMarkdown`: the marketing pages as Markdown for agents, written from the same copy as the
//! HTML pages, and `llms.txt`.

use serde_json::{Map, Value};

use super::{comparison_pages, content, integrations_page, list, text};
use crate::services::documentation::{self, Tree};

/// `comparison($page, $locale)`: a page as [`comparison_pages::find`] gives it.
#[must_use]
pub fn comparison(page: &Map<String, Value>, locale: &str) -> String {
    let labels = content().labels(locale);
    let label = |key: &str| labels.get(key).map_or("", String::as_str);
    let rival = text(page, "rival");
    let with_rival = |key: &str| label(key).replace(":rival", rival);

    let mut lines = vec![
        format!("# {}", text(page, "heading")),
        String::new(),
        format!("> {}", text(page, "description")),
        String::new(),
        text(page, "intro").to_owned(),
        String::new(),
        format!("## {}", label("head_to_head")),
        String::new(),
        format!("| {} | {rival} | Whisper Money |", label("dimension")),
        "| --- | --- | --- |".to_owned(),
    ];
    for row in objects(page, "rows") {
        lines.push(format!(
            "| {} | {} | {} |",
            cell(text(row, "dimension")),
            cell(text(row, "rival")),
            cell(text(row, "whisper"))
        ));
    }
    lines.extend([
        String::new(),
        format!("## {}", text(page, "narrative_title")),
        String::new(),
    ]);
    for paragraph in strings(page, "narrative") {
        lines.extend([paragraph.to_owned(), String::new()]);
    }
    lines.extend([format!("## {}", with_rival("changes")), String::new()]);
    for bullet in strings(page, "bullets") {
        lines.push(format!("- {bullet}"));
    }
    lines.extend([
        String::new(),
        format!("## {}", with_rival("migration")),
        String::new(),
        text(page, "migration_intro").to_owned(),
        String::new(),
    ]);
    for (index, step) in objects(page, "migration_steps").enumerate() {
        lines.extend([
            format!("{}. **{}** — {}", index + 1, text(step, "title"), text(step, "body")),
            String::new(),
        ]);
    }
    lines.extend([format!("## {}", label("testimonials")), String::new()]);
    for quote in objects(page, "testimonials") {
        lines.extend([
            format!("> {}", text(quote, "text")),
            ">".to_owned(),
            format!("> — {}", text(quote, "name")),
            String::new(),
        ]);
    }
    lines.extend([
        format!("## {}", with_rival("closing")),
        String::new(),
        text(page, "closing_body").to_owned(),
        String::new(),
    ]);

    lines.join("\n")
}

/// `integrations($locale)`: the list the integrations page renders.
#[must_use]
pub fn integrations(locale: &str) -> String {
    let countries = integrations_page::countries(locale);
    let copy = integrations_page::content_for(locale, &countries);
    let mut lines = vec![
        format!("# {}", text(&copy, "heading")),
        String::new(),
        format!("> {}", text(&copy, "description")),
        String::new(),
        text(&copy, "intro").to_owned(),
        String::new(),
        format!("## {}", text(&copy, "banks_title")),
        String::new(),
        text(&copy, "banks_intro").to_owned(),
        String::new(),
        text(&copy, "banks_note").to_owned(),
        String::new(),
    ];
    for country in countries {
        // A key marks what connects with a code the user creates, as the page's icon does.
        let names: Vec<String> = country
            .entries
            .iter()
            .map(|entry| {
                if entry.key {
                    format!("{} (key)", entry.name)
                } else {
                    entry.name.clone()
                }
            })
            .collect();
        lines.extend([
            format!("### {} ({})", country.name, country.code),
            String::new(),
            names.join(", "),
            String::new(),
        ]);
    }
    lines.extend([
        format!("## {}", text(&copy, "importer_title")),
        String::new(),
        text(&copy, "importer_body").to_owned(),
        String::new(),
        format!("## {}", text(&copy, "notes_title")),
        String::new(),
    ]);
    for note in strings(&copy, "notes") {
        lines.push(format!("- {note}"));
    }
    lines.extend([
        String::new(),
        format!("## {}", text(&copy, "closing_title")),
        String::new(),
        text(&copy, "closing_body").to_owned(),
        String::new(),
    ]);

    lines.join("\n")
}

/// `landing($locale)`: the product summary, then the comparison pages.
#[must_use]
pub fn landing(locale: &str, root: &str) -> String {
    let landing = content().landing(locale);
    let mut lines = vec![
        format!("# {}", landing.title),
        String::new(),
        landing.summary.clone(),
        String::new(),
    ];
    for (heading, points) in &landing.sections {
        lines.extend([format!("## {heading}"), String::new()]);
        lines.extend(points.iter().map(|point| format!("- {point}")));
        lines.push(String::new());
    }
    lines.push(
        if locale == "es" {
            "## Comparativas"
        } else {
            "## Comparisons"
        }
        .to_owned(),
    );
    lines.push(String::new());
    for page in comparison_pages::index(locale, root) {
        lines.push(format!("- [{}]({})", page.heading, page.url));
    }
    lines.push(String::new());

    lines.join("\n")
}

/// `llms()`: what the site has and where, for crawlers. `documentation_root` is where the
/// documentation pages are read from.
#[must_use]
pub fn llms(root: &str, documentation_root: &std::path::Path) -> String {
    let root = root.trim_end_matches('/');
    let mut lines = vec![
        "# Whisper Money".to_owned(),
        String::new(),
        format!("> {}", content().landing("en").summary),
        String::new(),
        "## Product".to_owned(),
        String::new(),
        format!(
            "- [Product summary]({root}/index.md): what Whisper Money does, what it does not do, pricing and platforms."
        ),
        format!("- [Whisper Money]({root}/): the landing page."),
        format!("- [Privacy policy]({root}/privacy)"),
        format!("- [Terms of service]({root}/terms)"),
    ];
    for locale in &content().locales {
        let link = integrations_page::link(locale, root);
        let language = if locale == "es" { "Spanish" } else { "English" };
        lines.push(format!(
            "- [{}]({}): every bank and app that can be connected, in {language}. Also at {}.md",
            link.heading, link.url, link.url
        ));
    }
    lines.push(String::new());
    for locale in &content().locales {
        let title = if locale == "es" {
            "Comparativas (español)"
        } else {
            "Comparisons (English)"
        };
        lines.extend([format!("## {title}"), String::new()]);
        for page in comparison_pages::index(locale, root) {
            lines.push(format!("- [{}]({}.md): {}", page.heading, page.url, page.url));
        }
        lines.push(String::new());
    }
    lines.extend(api_index(root, documentation_root));
    lines.extend(documentation_index(root, documentation_root));
    lines.extend([
        "## Notes".to_owned(),
        String::new(),
        "- Every page is available as Markdown by appending `.md` to its URL.".to_owned(),
        "- Claims about competitors are quoted from those competitors' own public pages, with the date they were checked stated in the page.".to_owned(),
        "- Data is stored unencrypted at rest in our own database; the code is public at https://github.com/whisper-money/whisper-money.".to_owned(),
        String::new(),
    ]);

    lines.join("\n")
}

/// The public API: the OpenAPI spec and the `api` pages of the documentation.
fn api_index(root: &str, documentation_root: &std::path::Path) -> Vec<String> {
    let mut lines = vec![
        "## API".to_owned(),
        String::new(),
        format!(
            "- [OpenAPI spec]({root}/api/v1/openapi.json): the whole REST API (`/api/v1`) as an OpenAPI 3.1 document. No token needed."
        ),
    ];
    for page in Tree::read(documentation_root, "en").pages() {
        if page.slug == "api" || page.slug.starts_with("api/") {
            lines.push(format!(
                "- [{}]({}): {}",
                page.title,
                documentation::page_url(&page.slug, "en", true, root),
                page.description
            ));
        }
    }
    lines.push(String::new());
    lines
}

/// The documentation, page by page, in every language it is written in.
fn documentation_index(root: &str, documentation_root: &std::path::Path) -> Vec<String> {
    let mut lines = Vec::new();
    for (locale, _) in documentation::LOCALES {
        let tree = Tree::read(documentation_root, locale);
        if tree.pages().is_empty() {
            continue;
        }
        let (title, index, description) = if locale == "es" {
            (
                "Documentación (español)",
                "Índice completo",
                "todas las páginas de abajo en una lista, con las páginas anidadas bajo cada una.",
            )
        } else {
            (
                "Documentation (English)",
                "Full index",
                "every page below in one list, with the pages nested under each one.",
            )
        };
        lines.extend([
            format!("## {title}"),
            String::new(),
            format!("- [{index}]({}): {description}", documentation::index_url(locale, root)),
        ]);
        // The English-only pages (the API reference) are listed once, in English.
        for page in tree
            .pages()
            .iter()
            .filter(|page| page.locales.iter().any(|written| written == locale))
        {
            lines.push(format!(
                "- [{}]({}): {} Also at {}",
                page.title,
                documentation::page_url(&page.slug, locale, true, root),
                page.description,
                documentation::page_url(&page.slug, locale, false, root)
            ));
        }
        lines.push(String::new());
    }
    lines
}

/// Table cells cannot carry the pipe that would end them early.
fn cell(value: &str) -> String {
    value.replace('|', "\\|")
}

fn strings<'copy>(copy: &'copy Map<String, Value>, key: &str) -> impl Iterator<Item = &'copy str> {
    list(copy, key).iter().filter_map(Value::as_str)
}

fn objects<'copy>(copy: &'copy Map<String, Value>, key: &str) -> impl Iterator<Item = &'copy Map<String, Value>> {
    list(copy, key).iter().filter_map(Value::as_object)
}
