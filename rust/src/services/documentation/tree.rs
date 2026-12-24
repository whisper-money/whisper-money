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
    use std::path::{Path, PathBuf};

    use super::super::LOCALES;
    use super::{Node, Tree};

    /// Documentation files written to disk, since the file layout is the navigation.
    struct Fixture(PathBuf);

    impl Fixture {
        fn new(files: &[(&str, &str)]) -> Self {
            let root = std::env::temp_dir().join(format!("documentation-tree-{}", laravel::str::uuid()));
            for (path, contents) in files {
                let path = root.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, contents).unwrap();
            }

            Self(root)
        }

        fn read(&self, locale: &str) -> Tree {
            Tree::read(&self.0, locale)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn slugs(tree: &Tree) -> Vec<&str> {
        tree.pages().iter().map(|page| page.slug.as_str()).collect()
    }

    /// The pages this repository ships.
    fn shipped(locale: &str) -> Tree {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/docs/documentation");

        Tree::read(&root, locale)
    }

    #[test]
    fn hidden_files_and_directories_are_not_pages() {
        let files = Fixture::new(&[
            ("10-visible-en.md", "# Visible\n"),
            (".20-hidden-en.md", "# Hidden\n"),
            (".drafts/30-draft-en.md", "# Draft\n"),
        ]);

        assert_eq!(slugs(&files.read("en")), ["visible"]);
    }

    #[test]
    fn a_page_takes_its_title_and_description_from_the_markdown() {
        let files = Fixture::new(&[(
            "getting-started-en.md",
            "# Getting started\n\nHow to begin.\n\n{{TOC}}\n\n## A section\n\nBody.\n",
        )]);
        let tree = files.read("en");
        let page = tree.find("getting-started").expect("the page");

        assert_eq!(page.title, "Getting started");
        assert_eq!(page.description, "How to begin.");
    }

    #[test]
    fn a_page_without_a_file_in_the_language_is_the_english_one() {
        let files = Fixture::new(&[("accounts-en.md", "# Accounts\n")]);

        assert_eq!(files.read("es").find("accounts").expect("the page").title, "Accounts");
    }

    #[test]
    fn a_page_without_an_english_file_is_not_published() {
        let files = Fixture::new(&[
            ("accounts-en.md", "# Accounts\n"),
            ("presupuestos-es.md", "# Presupuestos\n"),
        ]);
        let tree = files.read("es");

        assert_eq!(slugs(&tree), ["accounts"]);
        assert!(tree.find("presupuestos").is_none());
    }

    #[test]
    fn a_section_groups_its_pages_under_a_title_in_the_language_asked_for() {
        let files = Fixture::new(&[
            ("your-data/section.md", "- en: Your data\n- es: Tus datos\n"),
            ("your-data/accounts-en.md", "# Accounts\n"),
        ]);

        for (locale, title) in [("es", "Tus datos"), ("en", "Your data")] {
            let tree = files.read(locale);
            let [Node::Section(section)] = tree.nodes() else {
                panic!("one section: {:?}", tree.nodes());
            };
            assert_eq!(section.id, "your-data");
            assert_eq!(section.title, title);
            assert!(matches!(&section.children[..], [Node::Page(page)] if page.slug == "accounts"));
        }
    }

    #[test]
    fn a_section_without_a_section_file_is_named_after_its_directory() {
        let files = Fixture::new(&[("your-data/accounts-en.md", "# Accounts\n")]);

        assert_eq!(files.read("en").nodes()[0].title(), "Your Data");
    }

    #[test]
    fn a_directory_named_after_a_page_holds_its_children() {
        let files = Fixture::new(&[
            ("your-data/section.md", "- en: Your data\n"),
            ("your-data/accounts-en.md", "# Accounts\n"),
            ("your-data/accounts/account-types-en.md", "# Account types\n"),
            ("your-data/accounts/account-types/savings-en.md", "# Savings\n"),
        ]);
        let tree = files.read("en");
        let mut nodes = tree.nodes()[0].children();

        for slug in ["accounts", "accounts/account-types", "accounts/account-types/savings"] {
            let [Node::Page(page)] = nodes else {
                panic!("only {slug}: {nodes:?}");
            };
            assert_eq!(page.slug, slug);
            nodes = &page.children;
        }
    }

    #[test]
    fn entries_without_a_prefix_go_by_name_after_the_ones_with_one() {
        let files = Fixture::new(&[
            ("zebra-en.md", "# Zebra\n"),
            ("apple-en.md", "# Apple\n"),
            ("10-first-en.md", "# First\n"),
        ]);

        assert_eq!(slugs(&files.read("en")), ["first", "apple", "zebra"]);
    }

    #[test]
    fn only_markdown_with_a_language_suffix_is_a_page() {
        let files = Fixture::new(&[
            ("accounts-en.md", "# Accounts\n"),
            ("README.md", "# Not a page\n"),
            ("notes.txt", "Not markdown."),
        ]);

        assert_eq!(slugs(&files.read("en")), ["accounts"]);
    }

    #[test]
    fn every_page_that_ships_has_an_english_file_and_a_slug_of_its_own() {
        let english = shipped("en");
        let slugs_in_english = slugs(&english);
        let mut unique = slugs_in_english.clone();
        unique.sort_unstable();
        unique.dedup();

        assert!(!slugs_in_english.is_empty());
        assert_eq!(unique.len(), slugs_in_english.len());
        for (locale, _) in LOCALES {
            assert_eq!(slugs(&shipped(locale)), slugs_in_english, "{locale}");
        }
    }

    #[test]
    fn every_page_that_ships_has_a_title_and_a_description() {
        for (locale, _) in LOCALES {
            for page in shipped(locale).pages() {
                assert!(!page.title.is_empty(), "{locale}: {}", page.slug);
                assert!(!page.description.is_empty(), "{locale}: {}", page.slug);
            }
        }
    }
}
