use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;

use super::markdown::lines;
use super::{FALLBACK_LOCALE, TOC_PLACEHOLDER};
use crate::support::php_str;

/// `10-account-types-en.md`: an optional order, the slug, the language.
static PAGE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:([0-9]+)[-_])?(.+)-((?i-u:[a-z]{2}(?:[-_][a-z]{2})?))\.(?i-u:md)$").expect("valid")
});

static DIRECTORY_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:([0-9]+)[-_])?(.+)$").expect("valid"));

/// `- en: Your data`, or `en: Your data`, inside a section.md.
static SECTION_TITLE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\t\n\x0B\x0C\r ]*[-*]?[\t\n\x0B\x0C\r ]*((?i-u:[a-z]{2}(?:[-_][a-z]{2})?))[\t\n\x0B\x0C\r ]*:[\t\n\x0B\x0C\r ]*(.+?)[\t\n\x0B\x0C\r ]*$")
        .expect("valid")
});

/// `<!-- title es: Referencia de la API -->`, inside a page.
static PAGE_TITLE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^<!--[\t\n\x0B\x0C\r ]*(?i-u:title)[\t\n\x0B\x0C\r ]+((?i-u:[a-z]{2}(?:[-_][a-z]{2})?))[\t\n\x0B\x0C\r ]*:[\t\n\x0B\x0C\r ]*(.+?)[\t\n\x0B\x0C\r ]*-->$")
        .expect("valid")
});

static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#[\t\n\x0B\x0C\r ]+(.+?)[\t\n\x0B\x0C\r ]*#*$").expect("valid"));

static NOT_PROSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[#<>\-*|`0-9]").expect("valid"));

const SECTION_FILE: &str = "section.md";

/// A page of the documentation, in the language the tree was read in.
#[derive(Clone, Debug)]
pub struct Page {
    pub slug: String,
    pub order: i64,
    pub title: String,
    pub description: String,
    pub file: PathBuf,
    /// The languages the page is written in, sorted.
    pub locales: Vec<String>,
    pub children: Vec<Node>,
}

/// A titled group of pages in the sidebar, which stays out of their slugs.
#[derive(Clone, Debug)]
pub struct Section {
    pub id: String,
    pub order: i64,
    pub title: String,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug)]
pub enum Node {
    Page(Page),
    Section(Section),
}

impl Node {
    #[must_use]
    pub fn children(&self) -> &[Self] {
        match self {
            Self::Page(page) => &page.children,
            Self::Section(section) => &section.children,
        }
    }

    fn order(&self) -> i64 {
        match self {
            Self::Page(page) => page.order,
            Self::Section(section) => section.order,
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::Page(page) => &page.title,
            Self::Section(section) => &section.title,
        }
    }
}

/// `DocumentationTree`: the navigation, read from the file layout under the documentation root.
///
/// The directory structure is the tree: `<name>-<lang>.md` is a page, a directory holding a
/// `section.md` is a titled group, and a directory named after a page holds its children. A
/// leading `10-` orders an entry and never reaches its slug. A page with no English file is not
/// published, and a language without a file falls back to English.
#[derive(Clone, Debug)]
pub struct Tree {
    nodes: Vec<Node>,
    pages: Vec<Page>,
}

impl Tree {
    /// The tree in `locale`, empty when the root is not a directory.
    #[must_use]
    pub fn read(root: &Path, locale: &str) -> Self {
        let nodes = if root.is_dir() {
            scan(root, "", locale)
        } else {
            Vec::new()
        };
        let mut pages = Vec::new();
        flatten(&nodes, &mut pages);

        Self { nodes, pages }
    }

    /// The tree in navigation order.
    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Every page, flattened in navigation order.
    #[must_use]
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    #[must_use]
    pub fn find(&self, slug: &str) -> Option<&Page> {
        self.pages.iter().find(|page| page.slug == slug)
    }
}

fn flatten(nodes: &[Node], pages: &mut Vec<Page>) {
    for node in nodes {
        if let Node::Page(page) = node {
            pages.push(page.clone());
        }
        flatten(node.children(), pages);
    }
}

fn scan(directory: &Path, prefix: &str, locale: &str) -> Vec<Node> {
    let mut directories = subdirectories(directory);
    let mut nodes = Vec::new();

    for (name, (order, files)) in page_groups(directory) {
        let Some(fallback) = files.get(FALLBACK_LOCALE) else {
            continue;
        };
        let file = files.get(locale).unwrap_or(fallback).clone();
        let slug = format!("{prefix}{name}");
        let children = directories.shift_remove(&name).map(|(_, path)| path);
        let (title, description) = metadata(&file, locale);
        let mut locales: Vec<String> = files.keys().cloned().collect();
        locales.sort();

        nodes.push(Node::Page(Page {
            children: children
                .map(|path| scan(&path, &format!("{slug}/"), locale))
                .unwrap_or_default(),
            slug,
            order,
            title,
            description,
            file,
            locales,
        }));
    }

    for (id, (order, path)) in directories {
        nodes.push(Node::Section(Section {
            title: section_title(&path, &id, locale),
            children: scan(&path, prefix, locale),
            id,
            order,
        }));
    }

    nodes.sort_by(|first, second| {
        first
            .order()
            .cmp(&second.order())
            .then_with(|| first.title().as_bytes().cmp(second.title().as_bytes()))
    });
    nodes
}

/// File or directory names in a directory, sorted the way Symfony's Finder sorts them and, as it
/// does by default, without hidden ones.
fn entries(directory: &Path, directories: bool) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() == directories && !file_name(path).starts_with('.'))
        .collect();
    entries.sort_by(|first, second| first.file_name().cmp(&second.file_name()));
    entries
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The pages in a directory, one entry per name, holding every language there is a file for.
fn page_groups(directory: &Path) -> IndexMap<String, (i64, IndexMap<String, PathBuf>)> {
    let mut groups: IndexMap<String, (i64, IndexMap<String, PathBuf>)> = IndexMap::new();

    for path in entries(directory, false) {
        let name = file_name(&path);
        let Some(captures) = PAGE_PATTERN.captures(&name) else {
            continue;
        };
        let group = groups.entry(captures[2].to_owned()).or_insert_with(|| {
            (
                order(captures.get(1).map_or("", |prefix| prefix.as_str())),
                IndexMap::new(),
            )
        });
        group.1.insert(normalize_locale(&captures[3]), path.clone());
    }

    groups
}

fn subdirectories(directory: &Path) -> IndexMap<String, (i64, PathBuf)> {
    let mut entries_by_name = IndexMap::new();

    for path in entries(directory, true) {
        let name = file_name(&path);
        if let Some(captures) = DIRECTORY_PATTERN.captures(&name) {
            entries_by_name.insert(
                captures[2].to_owned(),
                (
                    order(captures.get(1).map_or("", |prefix| prefix.as_str())),
                    path.clone(),
                ),
            );
        }
    }

    entries_by_name
}

/// A section is titled by its own section.md, and falls back to its directory name.
fn section_title(directory: &Path, id: &str, locale: &str) -> String {
    let Ok(contents) = std::fs::read_to_string(directory.join(SECTION_FILE)) else {
        return headline(id);
    };
    let mut titles = IndexMap::new();
    for line in lines(&contents) {
        if let Some(captures) = SECTION_TITLE_PATTERN.captures(line) {
            titles.insert(normalize_locale(&captures[1]), captures[2].to_owned());
        }
    }

    titles
        .get(locale)
        .or_else(|| titles.get(FALLBACK_LOCALE))
        .cloned()
        .unwrap_or_else(|| headline(id))
}

/// A page's heading is its title, and the first sentence under it its description.
pub fn metadata(file: &Path, locale: &str) -> (String, String) {
    let contents = std::fs::read_to_string(file).unwrap_or_default();
    let mut title = String::new();
    let mut description = String::new();

    for line in lines(&contents) {
        let line = php_str::trim(line);
        if title.is_empty() {
            if let Some(captures) = HEADING.captures(line) {
                captures[1].clone_into(&mut title);
            }
            continue;
        }
        if is_prose(line) {
            line.clone_into(&mut description);
            break;
        }
    }

    (localized_title(&contents, locale).unwrap_or(title), description)
}

/// The name a page gives itself in this language when its heading is in another one.
fn localized_title(contents: &str, locale: &str) -> Option<String> {
    PAGE_TITLE_PATTERN
        .captures_iter(contents)
        .find(|captures| normalize_locale(&captures[1]) == locale)
        .map(|captures| captures[2].to_owned())
}

fn is_prose(line: &str) -> bool {
    !line.is_empty() && line != TOC_PLACEHOLDER && !NOT_PROSE.is_match(line)
}

/// An entry without a numeric prefix sorts after the ones that asked for a position.
fn order(prefix: &str) -> i64 {
    if prefix.is_empty() {
        i64::MAX
    } else {
        prefix.parse().unwrap_or(i64::MAX)
    }
}

fn normalize_locale(locale: &str) -> String {
    locale.replace('_', "-").to_lowercase()
}

/// `Str::headline()` of a directory name: its words, each capitalised.
fn headline(id: &str) -> String {
    php_str::title(id)
        .split(['-', '_', ' '])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::Tree;

    #[test]
    fn hidden_files_and_directories_are_not_pages() {
        let root = std::env::temp_dir().join(format!("documentation-tree-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".drafts")).unwrap();
        std::fs::write(root.join("10-visible-en.md"), "# Visible\n").unwrap();
        std::fs::write(root.join(".20-hidden-en.md"), "# Hidden\n").unwrap();
        std::fs::write(root.join(".drafts/30-draft-en.md"), "# Draft\n").unwrap();

        let tree = Tree::read(&root, "en");
        let slugs: Vec<&str> = tree.pages().iter().map(|page| page.slug.as_str()).collect();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(slugs, ["visible"]);
    }
}
