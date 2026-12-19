//! `DocumentationMarkdown`: a page's Markdown as the HTML the page renders and the heading list its
//! "on this page" rail is built from, and as the plain Markdown served to agents.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Serialize;

use super::TOC_PLACEHOLDER;
use crate::support::{commonmark, php_str};

/// The line inside a mermaid block that names the drawing the page shows in its place.
const DIAGRAM_MARKER: &str = "%% diagram:";

/// Screenshots are taken at twice the size they are shown at.
const SCREENSHOT_DENSITY: f64 = 2.0;

const VIDEO_EXTENSIONS: [&str; 2] = [".mp4", ".webm"];

const POSTER_SUFFIX: &str = "-poster.jpg";

/// PCRE's `\s` without `/u`.
const SPACE: &str = r"[\t\n\x0B\x0C\r ]";

/// A heading in a page's contents, numbered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Heading {
    pub level: usize,
    pub title: String,
    pub id: String,
    pub number: String,
}

/// The page's HTML and its contents.
#[derive(Clone, Debug)]
pub struct Rendered {
    pub html: String,
    pub headings: Vec<Heading>,
}

/// `DocumentationMarkdown::render()`. `public` is where screenshots and recordings are looked up,
/// `diagrams` where the drawings a mermaid block names are.
#[must_use]
pub fn render(markdown: &str, levels: &[usize], public: &Path, diagrams: &Path) -> Rendered {
    let (without_diagrams, diagram_html) = extract_diagram_blocks(markdown, diagrams);
    let (without_cards, card_html) = extract_card_blocks(&without_diagrams);
    let headings = headings(markdown, levels);
    let html = commonmark::markdown(&without_toc_placeholder(&without_cards));
    let html = replace_placeholders(html, card_html.into_iter().chain(diagram_html));

    Rendered {
        html: with_themed_images(&add_heading_ids(&html, &headings, levels), public),
        headings,
    }
}

/// `DocumentationMarkdown::forAgents()`: the source, minus the placeholder the HTML page fills in
/// and the wrappers that only mean something to it, with its links made absolute on `root`.
#[must_use]
pub fn for_agents(markdown: &str, root: &str) -> String {
    let markdown = with_absolute_urls(&without_toc_placeholder(markdown), root);
    let kept: Vec<&str> = lines(&markdown)
        .filter(|line| !is_layout_markup(php_str::trim(line)))
        .collect();

    format!("{}\n", php_str::trim(&squeeze_blank_lines(&kept.join("\n"))))
}

/// `preg_replace('/\n{3,}/', "\n\n", …)`.
#[must_use]
pub fn squeeze_blank_lines(text: &str) -> String {
    static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").expect("valid"));
    BLANK_LINES.replace_all(text, "\n\n").into_owned()
}

fn is_layout_markup(line: &str) -> bool {
    matches!(
        line,
        "<div class=\"cards-wrapper\">" | "<div class=\"card\">" | "</div>"
    ) || line.starts_with(DIAGRAM_MARKER)
}

/// A mermaid block that names a drawing is lifted out before the Markdown is rendered, and the SVG
/// goes back in once the page around it is HTML. Anything else keeps the block as written.
fn extract_diagram_blocks(markdown: &str, diagrams: &Path) -> (String, Vec<(String, String)>) {
    static MERMAID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?ms)^```mermaid(?:\r\n|\n|\r|\x0B|\x0C)(.*?)^```$").expect("valid"));
    let mut blocks = Vec::new();
    let replaced = MERMAID.replace_all(markdown, |captures: &Captures| {
        let Some(svg) = diagram_svg(&captures[1], diagrams) else {
            return captures[0].to_owned();
        };
        let placeholder = format!("DOCUMENTATION_DIAGRAM_{}", blocks.len());
        blocks.push((
            placeholder.clone(),
            format!("<div class=\"documentation-diagram\">{svg}</div>"),
        ));
        placeholder
    });

    (replaced.into_owned(), blocks)
}

fn diagram_svg(definition: &str, diagrams: &Path) -> Option<String> {
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*%% diagram:[ \t]*([a-z0-9-]+)[ \t]*$").expect("valid"));
    let name = NAMED.captures(definition)?;
    let svg = std::fs::read_to_string(diagrams.join(format!("{}.svg", &name[1]))).ok()?;

    Some(php_str::trim(&svg).to_owned())
}

/// Card blocks are HTML islands in the Markdown, lifted out, rendered on their own and put back
/// once the page around them is HTML.
fn extract_card_blocks(markdown: &str) -> (String, Vec<(String, String)>) {
    let mut blocks = Vec::new();
    let mut output: Vec<String> = Vec::new();
    let mut inside_wrapper = false;
    let mut inside_card = false;
    let mut cards: Vec<String> = Vec::new();
    let mut card_lines: Vec<&str> = Vec::new();

    for line in lines(markdown) {
        let trimmed = php_str::trim(line);
        if !inside_wrapper {
            if trimmed == "<div class=\"cards-wrapper\">" {
                inside_wrapper = true;
                cards.clear();
            } else {
                output.push(line.to_owned());
            }
            continue;
        }
        if !inside_card && trimmed == "<div class=\"card\">" {
            inside_card = true;
            card_lines.clear();
            continue;
        }
        if trimmed != "</div>" {
            if inside_card {
                card_lines.push(line);
            }
            continue;
        }
        if inside_card {
            inside_card = false;
            cards.push(php_str::trim(&card_lines.join("\n")).to_owned());
            card_lines.clear();
            continue;
        }
        let placeholder = format!("DOCUMENTATION_CARDS_{}", blocks.len());
        blocks.push((placeholder.clone(), cards_html(&cards)));
        output.push(placeholder);
        inside_wrapper = false;
        cards.clear();
    }

    (output.join("\n"), blocks)
}

fn cards_html(cards: &[String]) -> String {
    let items: String = cards
        .iter()
        .filter(|card| !card.is_empty() && card.as_str() != "0")
        .map(|card| format!("<section class=\"card\">{}</section>", commonmark::markdown(card)))
        .collect();

    if items.is_empty() {
        items
    } else {
        format!("<div class=\"cards-wrapper\">{items}</div>")
    }
}

/// `str_replace(["<p>{$placeholder}</p>", $placeholder], $block, $html)`, block by block.
fn replace_placeholders(mut html: String, blocks: impl Iterator<Item = (String, String)>) -> String {
    for (placeholder, block) in blocks {
        html = html
            .replace(&format!("<p>{placeholder}</p>"), &block)
            .replace(&placeholder, &block);
    }
    html
}

fn without_toc_placeholder(markdown: &str) -> String {
    markdown.replace(TOC_PLACEHOLDER, "")
}

/// Links and image paths become absolute, so a page read on its own leads to the pages it points
/// at: `url($path)`.
fn with_absolute_urls(markdown: &str, root: &str) -> String {
    static RELATIVE_LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\]\((/[^)\t\n\x0B\x0C\r ]*)\)").expect("valid"));
    RELATIVE_LINK
        .replace_all(markdown, |captures: &Captures| {
            format!("]({})", url(root, &captures[1]))
        })
        .into_owned()
}

/// `url($path)` for a path on the app: the root and the path, trimmed of slashes, its query kept. A
/// protocol-relative `//host/…` is already a URL to Laravel, and stays as it is.
#[must_use]
pub fn url(root: &str, path: &str) -> String {
    if path.starts_with("//") {
        return path.to_owned();
    }
    let (path, query) = path.find('?').map_or((path, ""), |at| path.split_at(at));
    let path = path.trim_matches('/');
    let absolute = format!("{}/{path}", root.trim_end_matches('/'));

    format!("{}{query}", absolute.trim_end_matches('/'))
}

/// The headings that make up the contents of a page, numbered.
#[must_use]
pub fn headings(markdown: &str, levels: &[usize]) -> Vec<Heading> {
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?m)^(#{{1,6}}){SPACE}+(.+?){SPACE}*#*{SPACE}*$")).expect("valid"));
    let mut used: HashMap<String, usize> = HashMap::new();
    let mut headings = Vec::new();

    for captures in HEADING.captures_iter(markdown) {
        let level = captures[1].len();
        if !levels.contains(&level) {
            continue;
        }
        let title = plain_heading_text(&captures[2]);
        let id = unique_heading_id(&title, &mut used);
        headings.push((level, title, id));
    }

    numbered(headings, levels)
}

fn plain_heading_text(heading: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("valid"));
    let html = commonmark::inline_markdown(heading);
    let text = TAG.replace_all(&html, "");
    let decoded = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&");

    php_str::trim(&decoded).to_owned()
}

fn unique_heading_id(title: &str, used: &mut HashMap<String, usize>) -> String {
    let base = php_str::slug(title);
    let base = if base.is_empty() { "section".to_owned() } else { base };
    let count = used.entry(base.clone()).or_insert(0);
    *count += 1;

    if *count == 1 { base } else { format!("{base}-{count}") }
}

/// Section numbers, so the contents reads 1, 2, 2.1, 2.2, 3.
fn numbered(headings: Vec<(usize, String, String)>, levels: &[usize]) -> Vec<Heading> {
    let mut counts: HashMap<usize, usize> = HashMap::new();

    headings
        .into_iter()
        .map(|(heading_level, title, id)| {
            for &level in levels {
                if level > heading_level {
                    counts.remove(&level);
                }
                if level < heading_level && !counts.contains_key(&level) {
                    counts.insert(level, 1);
                }
            }
            *counts.entry(heading_level).or_insert(0) += 1;
            let number = levels
                .iter()
                .filter(|level| **level <= heading_level)
                .filter_map(|level| counts.get(level))
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(".");

            Heading {
                level: heading_level,
                title,
                id,
                number,
            }
        })
        .collect()
}

/// Each `<hN>` of a contents level, in order, gets the id of the heading at its position:
/// `/<h([levels])>(.*?)<\/h\1>/s`.
fn add_heading_ids(html: &str, headings: &[Heading], levels: &[usize]) -> String {
    if headings.is_empty() || levels.is_empty() {
        return html.to_owned();
    }
    let mut output = String::with_capacity(html.len());
    let mut rest = html;
    let mut index = 0;

    while let Some(at) = rest.find("<h") {
        let after = &rest[at + 2..];
        let level = after
            .chars()
            .next()
            .and_then(|digit| digit.to_digit(10))
            .map(|digit| digit as usize)
            .filter(|level| after.get(1..2) == Some(">") && levels.contains(level));
        let closing = level.and_then(|level| after[2..].find(&format!("</h{level}>")).map(|end| (level, end)));
        let Some((level, end)) = closing else {
            output.push_str(&rest[..at + 2]);
            rest = after;
            continue;
        };
        output.push_str(&rest[..at]);
        let inner = &after[2..2 + end];
        match headings.get(index) {
            // A slug is letters, digits and dashes, so `e()` leaves it as it is.
            Some(heading) => output.push_str(&format!("<h{level} id=\"{}\">{inner}</h{level}>", heading.id)),
            None => output.push_str(&format!("<h{level}>{inner}</h{level}>")),
        }
        index += 1;
        rest = &after[2 + end + format!("</h{level}>").len()..];
    }
    output.push_str(rest);
    output
}

/// A screenshot is rendered twice, the file itself for light mode and its `-dark` twin for dark; a
/// recording becomes a video the reader controls.
fn with_themed_images(html: &str, public: &Path) -> String {
    static IMAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r#"<img src="([^"]*)" alt="([^"]*)"{SPACE}*/?>"#)).expect("valid"));
    IMAGE
        .replace_all(html, |captures: &Captures| {
            let light = &captures[1];
            let alt = &captures[2];
            if is_video(light) {
                return video(light, alt, public);
            }
            let dark = dark_twin(light, public).unwrap_or_else(|| light.to_owned());

            format!(
                "{}{}",
                image(light, alt, "documentation-shot--light", public),
                image(&dark, alt, "documentation-shot--dark", public)
            )
        })
        .into_owned()
}

fn is_video(src: &str) -> bool {
    let lower = src.to_ascii_lowercase();
    VIDEO_EXTENSIONS.iter().any(|extension| lower.ends_with(extension))
}

fn video(src: &str, alt: &str, public: &Path) -> String {
    let poster = poster(src, public)
        .map(|poster| format!(" poster=\"{poster}\""))
        .unwrap_or_default();

    format!(
        "<figure class=\"documentation-video\"><video src=\"{src}\" controls muted playsinline preload=\"metadata\"{poster} aria-label=\"{alt}\"></video><figcaption>{alt}</figcaption></figure>"
    )
}

fn image(src: &str, alt: &str, variant: &str, public: &Path) -> String {
    format!(
        "<img src=\"{src}\" alt=\"{alt}\" class=\"documentation-shot {variant}\"{} loading=\"lazy\" decoding=\"async\">",
        dimensions(src, public)
    )
}

fn public_file(src: &str, public: &Path) -> std::path::PathBuf {
    public.join(src.trim_start_matches('/'))
}

/// The size the browser should paint a screenshot at, when it is one of ours and can be measured.
fn dimensions(src: &str, public: &Path) -> String {
    let path = public_file(src, public);
    if !path.is_file() {
        return String::new();
    }
    let Ok(size) = imagesize::size(&path) else {
        return String::new();
    };
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let scaled = |pixels: usize| (pixels as f64 / SCREENSHOT_DENSITY).round() as i64;

    format!(" width=\"{}\" height=\"{}\"", scaled(size.width), scaled(size.height))
}

/// `demo.mp4` -> `demo-poster.jpg`, when that still has been written.
fn poster(src: &str, public: &Path) -> Option<String> {
    let poster = replace_extension(src, |_| POSTER_SUFFIX.to_owned())?;
    public_file(&poster, public).exists().then_some(poster)
}

/// `screenshot.png` -> `screenshot-dark.png`, when that file has been taken.
fn dark_twin(src: &str, public: &Path) -> Option<String> {
    let dark = replace_extension(src, |extension| format!("-dark{extension}"))?;
    public_file(&dark, public).exists().then_some(dark)
}

/// `preg_replace('/(\.[a-z0-9]+)$/i', …)`: the source with its extension replaced, or `None` when
/// it has none.
fn replace_extension(src: &str, replacement: impl Fn(&str) -> String) -> Option<String> {
    static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)\.[a-z0-9]+\n?$").expect("valid"));
    let found = EXTENSION.find(src)?;
    let extension = found.as_str().trim_end_matches('\n');
    let replaced = format!(
        "{}{}{}",
        &src[..found.start()],
        replacement(extension),
        &src[found.start() + extension.len()..]
    );

    (replaced != src).then_some(replaced)
}

/// `preg_split('/\R/', …)`. Without `/u` PHP also breaks at a lone `\x85` byte, which in UTF-8
/// is only ever the middle of a character (`Å`, `ą`): those stay whole here.
pub(super) fn lines(contents: &str) -> impl Iterator<Item = &str> {
    static LINE_BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r\n|\n|\r|\x0B|\x0C").expect("valid"));
    LINE_BREAK.split(contents)
}
