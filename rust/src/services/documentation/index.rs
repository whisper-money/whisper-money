//! `DocumentationIndex`: the Markdown index served at `/documentation.md`, and the footer every page
//! carries for agents so a page reached on its own still leads somewhere.

use super::markdown::squeeze_blank_lines;
use super::{Node, Page, Tree, index_url, page_url};

struct Labels {
    title: &'static str,
    intro: &'static str,
    children: &'static str,
    index: &'static str,
}

fn labels(locale: &str) -> Labels {
    if locale == "es" {
        Labels {
            title: "Documentación de Whisper Money",
            intro: "Todas las páginas de la documentación. Cada una está también en HTML en la misma dirección, sin el sufijo `.md`.",
            children: "Páginas dentro de esta:",
            index: "Índice completo de la documentación:",
        }
    } else {
        Labels {
            title: "Whisper Money documentation",
            intro: "Every page in the documentation. Each one is also served as HTML at the same address, without the `.md` suffix.",
            children: "Pages inside this one:",
            index: "Full documentation index:",
        }
    }
}

/// Every page, grouped the way the sidebar groups them and indented the way they are nested, each
/// pointing at its own Markdown on `root`.
#[must_use]
pub fn markdown(tree: &Tree, locale: &str, root: &str) -> String {
    let labels = labels(locale);
    let mut body = vec![
        format!("# {}", labels.title),
        String::new(),
        labels.intro.to_owned(),
        String::new(),
    ];
    body.extend(lines(tree.nodes(), locale, 0, root));

    format!(
        "{}\n",
        squeeze_blank_lines(&body.join("\n")).trim_matches(|character| " \t\n\r\0\x0B".contains(character))
    )
}

/// What a page ends with when an agent reads it: the pages nested under it and the index.
///
/// # Errors
///
/// A section nested straight under a page has no slug to link to, which PHP reads as an undefined
/// array key: a 500.
pub fn footer(page: &Page, locale: &str, root: &str) -> laravel::Result<String> {
    let labels = labels(locale);
    let mut lines = vec![String::new(), "---".to_owned(), String::new()];

    if !page.children.is_empty() {
        lines.push(labels.children.to_owned());
        lines.push(String::new());
        for child in &page.children {
            let Node::Page(child) = child else {
                laravel::abort!(500);
            };
            lines.push(entry(child, locale, 0, root));
        }
        lines.push(String::new());
    }
    lines.push(format!("{} {}", labels.index, index_url(locale, root)));
    lines.push(String::new());

    Ok(lines.join("\n"))
}

fn lines(nodes: &[Node], locale: &str, depth: usize, root: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for node in nodes {
        match node {
            Node::Section(section) => {
                lines.extend([String::new(), format!("## {}", section.title), String::new()]);
                lines.extend(self::lines(&section.children, locale, 0, root));
                lines.push(String::new());
            }
            Node::Page(page) => {
                lines.push(entry(page, locale, depth, root));
                lines.extend(self::lines(&page.children, locale, depth + 1, root));
            }
        }
    }
    lines
}

fn entry(page: &Page, locale: &str, depth: usize, root: &str) -> String {
    format!(
        "{}- [{}]({}): {}",
        "  ".repeat(depth),
        page.title,
        page_url(&page.slug, locale, true, root),
        page.description
    )
}
