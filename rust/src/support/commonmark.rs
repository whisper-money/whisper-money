//! `Str::markdown()` and `Str::inlineMarkdown()` as the PHP app calls them, with
//! `['html_input' => 'strip', 'allow_unsafe_links' => false]`: league/commonmark's GitHub flavoured
//! converter (tables, strikethrough, task lists, autolinks) and its HTML renderer, byte for byte.
//!
//! `pulldown-cmark` parses (both follow the CommonMark spec); the HTML is written here the way
//! league/commonmark writes it, because the two disagree on layout: a newline between every pair
//! of blocks, `<br />`, `<li>` padding that depends on how tight the list is, `align` on table
//! cells, percent-encoded link destinations. GitHub's extended autolinks (`www.…`, a bare
//! `https://…`, an email address), which `pulldown-cmark` does not read, are found in the text.
//!
//! Partial: a bare URL is read after entities and backslash escapes are decoded, where
//! league/commonmark reads the raw line (`http://x.example?a&amp;b` keeps its `&amp;` there), its
//! left edge is judged within its run of text, and IPv6 hosts are not autolinked. A strikethrough
//! with single tildes inside a word (`H~2~O`) stays text.

use std::sync::LazyLock;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag};
use regex::Regex;

/// The page as league/commonmark renders it.
#[must_use]
pub fn markdown(markdown: &str) -> String {
    let nodes = tree(markdown);
    let html = render_blocks(&nodes, false);

    if html.is_empty() { html } else { html + "\n" }
}

/// `Str::inlineMarkdown()`: the text's inline content only, without the paragraph around it.
///
/// league/commonmark reads it with no block syntax at all, so a leading `1. `, `- `, `> ` or
/// `<div>` stays text. `pulldown-cmark` always reads blocks, so the text is led by an ideographic
/// space, which opens no block and reads as the start of a line to the inline rules, and which is
/// taken off again before rendering.
#[must_use]
pub fn inline_markdown(markdown: &str) -> String {
    let mut nodes = tree(&format!("{INLINE_LEAD}{markdown}"));
    if let Some(Node::Paragraph { children, .. }) = nodes.first_mut()
        && let Some(Node::Text(text)) = children.first_mut()
        && let Some(rest) = text.strip_prefix(INLINE_LEAD)
    {
        *text = rest.to_owned();
    }
    let mut html = String::new();
    collect_inline(&nodes, &mut html);
    html
}

const INLINE_LEAD: char = '\u{3000}';

fn collect_inline(nodes: &[Node], html: &mut String) {
    for node in nodes {
        match node {
            Node::Paragraph { children, .. } | Node::Heading { children, .. } => {
                html.push_str(&render_inlines(children, false));
            }
            Node::BlockQuote(children) | Node::Item { children, .. } => collect_inline(children, html),
            Node::List { items, .. } => collect_inline(items, html),
            _ => {}
        }
    }
}

/// `Xml::escape()`.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        push_escaped(character, &mut escaped);
    }
    escaped
}

fn push_escaped(character: char, html: &mut String) {
    match character {
        '&' => html.push_str("&amp;"),
        '<' => html.push_str("&lt;"),
        '>' => html.push_str("&gt;"),
        '"' => html.push_str("&quot;"),
        other => html.push(other),
    }
}

#[derive(Debug)]
enum Node {
    Paragraph {
        tight: bool,
        children: Vec<Node>,
    },
    Heading {
        level: usize,
        children: Vec<Node>,
    },
    BlockQuote(Vec<Node>),
    CodeBlock {
        info: Option<String>,
        literal: String,
    },
    HtmlBlock,
    List {
        start: Option<u64>,
        tight: bool,
        items: Vec<Node>,
    },
    Item {
        children: Vec<Node>,
    },
    Rule,
    Table {
        alignments: Vec<Alignment>,
        head: Vec<Vec<Node>>,
        rows: Vec<Vec<Vec<Node>>>,
    },
    Text(String),
    Code(String),
    SoftBreak,
    HardBreak,
    InlineHtml,
    TaskMarker {
        checked: bool,
        source: String,
    },
    Emphasis(Vec<Node>),
    Strong(Vec<Node>),
    Strikethrough(Vec<Node>),
    Link {
        url: String,
        title: String,
        children: Vec<Node>,
    },
    Image {
        url: String,
        title: String,
        children: Vec<Node>,
    },
}

impl Node {
    const fn is_block(&self) -> bool {
        matches!(
            self,
            Self::Paragraph { .. }
                | Self::Heading { .. }
                | Self::BlockQuote(_)
                | Self::CodeBlock { .. }
                | Self::HtmlBlock
                | Self::List { .. }
                | Self::Item { .. }
                | Self::Rule
                | Self::Table { .. }
        )
    }
}

/// The document as a tree. `pulldown-cmark` gives a tight list's paragraphs no tags of their own,
/// so each run of inlines directly inside an item becomes a tight paragraph here, which is what
/// league/commonmark's tree holds.
fn tree(markdown: &str) -> Vec<Node> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut stack: Vec<(Option<Tag>, Vec<Node>)> = vec![(None, Vec::new())];

    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        match event {
            Event::Start(tag) => stack.push((Some(tag), Vec::new())),
            Event::End(_) => {
                let (tag, children) = stack.pop().expect("an end closes a start");
                let node = close(tag.expect("an end closes a tag"), children);
                push(&mut stack, node);
            }
            Event::Text(text) => push(&mut stack, Node::Text(text.into_string())),
            Event::Code(code) => push(&mut stack, Node::Code(code.into_string())),
            Event::Html(_) => {}
            Event::InlineHtml(_) => push(&mut stack, Node::InlineHtml),
            Event::SoftBreak => push(&mut stack, Node::SoftBreak),
            Event::HardBreak => push(&mut stack, Node::HardBreak),
            Event::Rule => push(&mut stack, Node::Rule),
            Event::TaskListMarker(checked) => push(
                &mut stack,
                Node::TaskMarker {
                    checked,
                    source: markdown[range].to_owned(),
                },
            ),
            _ => {}
        }
    }

    stack.pop().map(|(_, nodes)| nodes).unwrap_or_default()
}

fn push(stack: &mut [(Option<Tag>, Vec<Node>)], node: Node) {
    if let Some((_, children)) = stack.last_mut() {
        children.push(node);
    }
}

fn close(tag: Tag, children: Vec<Node>) -> Node {
    match tag {
        Tag::Paragraph => Node::Paragraph { tight: false, children },
        Tag::Heading { level, .. } => Node::Heading {
            level: level as usize,
            children,
        },
        Tag::BlockQuote(_) => Node::BlockQuote(children),
        Tag::CodeBlock(kind) => Node::CodeBlock {
            info: match kind {
                CodeBlockKind::Fenced(info) => Some(info.into_string()),
                CodeBlockKind::Indented => None,
            },
            literal: code_literal(children),
        },
        Tag::HtmlBlock => Node::HtmlBlock,
        Tag::List(start) => {
            let tight = children.iter().all(|item| match item {
                Node::Item { children } => !children.iter().any(|child| matches!(child, Node::Paragraph { .. })),
                _ => true,
            });
            let items = children
                .into_iter()
                .map(|item| match item {
                    Node::Item { children } if tight => Node::Item {
                        children: wrap_inlines(children),
                    },
                    other => other,
                })
                .collect();
            Node::List { start, tight, items }
        }
        Tag::Item => Node::Item {
            children: without_lone_task_marker(children),
        },
        Tag::Table(alignments) => {
            let mut head = Vec::new();
            let mut rows = Vec::new();
            for section in children {
                match section {
                    Node::Table { head: cells, .. } if !cells.is_empty() => head = cells,
                    Node::Table { rows: mut body, .. } => rows.append(&mut body),
                    _ => {}
                }
            }
            Node::Table { alignments, head, rows }
        }
        Tag::TableHead => Node::Table {
            alignments: Vec::new(),
            head: cells(children),
            rows: Vec::new(),
        },
        Tag::TableRow => Node::Table {
            alignments: Vec::new(),
            head: Vec::new(),
            rows: vec![cells(children)],
        },
        Tag::TableCell => Node::Paragraph { tight: true, children },
        Tag::Emphasis => Node::Emphasis(children),
        Tag::Strong => Node::Strong(children),
        Tag::Strikethrough => Node::Strikethrough(children),
        Tag::Link {
            link_type,
            dest_url,
            title,
            ..
        } => Node::Link {
            url: match link_type {
                LinkType::Email => format!("mailto:{}", encode_url(&dest_url)),
                _ => encode_url(&dest_url),
            },
            title: title.into_string(),
            children,
        },
        Tag::Image { dest_url, title, .. } => Node::Image {
            url: encode_url(&dest_url),
            title: title.into_string(),
            children,
        },
        _ => Node::Paragraph { tight: true, children },
    }
}

/// A code block's text always ends in a newline to league/commonmark, even where the document ends
/// without one.
fn code_literal(children: Vec<Node>) -> String {
    let mut literal: String = children
        .into_iter()
        .filter_map(|child| match child {
            Node::Text(text) => Some(text),
            _ => None,
        })
        .collect();
    if !literal.is_empty() && !literal.ends_with('\n') {
        literal.push('\n');
    }
    literal
}

/// An item holding nothing but `[ ]` is no task to league/commonmark, only that text.
fn without_lone_task_marker(children: Vec<Node>) -> Vec<Node> {
    match children.as_slice() {
        [Node::TaskMarker { source, .. }] => vec![Node::Text(source.trim_end().to_owned())],
        _ => children,
    }
}

fn cells(children: Vec<Node>) -> Vec<Vec<Node>> {
    children
        .into_iter()
        .map(|cell| match cell {
            Node::Paragraph { children, .. } => children,
            other => vec![other],
        })
        .collect()
}

/// A tight item's inlines, each run as a tight paragraph beside the item's other blocks.
fn wrap_inlines(children: Vec<Node>) -> Vec<Node> {
    let mut wrapped = Vec::new();
    let mut run = Vec::new();
    for child in children {
        if child.is_block() {
            if !run.is_empty() {
                wrapped.push(Node::Paragraph {
                    tight: true,
                    children: std::mem::take(&mut run),
                });
            }
            wrapped.push(child);
        } else {
            run.push(child);
        }
    }
    if !run.is_empty() {
        wrapped.push(Node::Paragraph {
            tight: true,
            children: run,
        });
    }
    wrapped
}

/// `HtmlRenderer::renderNodes()` over blocks: a newline between every two of them.
fn render_blocks(nodes: &[Node], tight: bool) -> String {
    nodes
        .iter()
        .map(|node| render_block(node, tight))
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_block(node: &Node, in_tight_list: bool) -> String {
    match node {
        Node::Paragraph { tight, children } if *tight || in_tight_list => render_inlines(children, false),
        Node::Paragraph { children, .. } => element("p", &[], &render_inlines(children, false)),
        Node::Heading { level, children } => element(&format!("h{level}"), &[], &render_inlines(children, false)),
        Node::BlockQuote(children) => {
            let filling = render_blocks(children, false);
            if filling.is_empty() {
                element("blockquote", &[], "\n")
            } else {
                element("blockquote", &[], &format!("\n{filling}\n"))
            }
        }
        Node::CodeBlock { info, literal } => {
            let class = info
                .as_deref()
                .and_then(|info| info.split_whitespace().next())
                .map(|word| {
                    if word.starts_with("language-") {
                        word.to_owned()
                    } else {
                        format!("language-{word}")
                    }
                });
            let attributes: Vec<(&str, String)> = class.into_iter().map(|class| ("class", class)).collect();
            element("pre", &[], &element("code", &attributes, &escape(literal)))
        }
        Node::HtmlBlock => String::new(),
        Node::List { start, tight, items } => {
            let tag = if start.is_some() { "ol" } else { "ul" };
            let attributes: Vec<(&str, String)> = start
                .filter(|start| *start != 1)
                .map(|start| ("start", start.to_string()))
                .into_iter()
                .collect();
            let rendered = items
                .iter()
                .map(|item| render_item(item, *tight))
                .collect::<Vec<_>>()
                .join("\n");
            element(tag, &attributes, &format!("\n{rendered}\n"))
        }
        Node::Item { .. } => render_item(node, false),
        Node::Rule => "<hr />".to_owned(),
        Node::Table { alignments, head, rows } => render_table(alignments, head, rows),
        Node::Text(_)
        | Node::Code(_)
        | Node::SoftBreak
        | Node::HardBreak
        | Node::InlineHtml
        | Node::TaskMarker { .. }
        | Node::Emphasis(_)
        | Node::Strong(_)
        | Node::Strikethrough(_)
        | Node::Link { .. }
        | Node::Image { .. } => render_inlines(std::slice::from_ref(node), false),
    }
}

fn render_item(item: &Node, tight: bool) -> String {
    let Node::Item { children } = item else {
        return render_block(item, tight);
    };
    let mut contents = render_blocks(children, tight);
    let separated = |child: Option<&Node>| match child {
        Some(Node::Paragraph { .. }) => !tight,
        Some(child) => child.is_block(),
        None => false,
    };
    if separated(children.first()) {
        contents.insert(0, '\n');
    }
    if separated(children.last()) {
        contents.push('\n');
    }
    element("li", &[], &contents)
}

fn render_table(alignments: &[Alignment], head: &[Vec<Node>], rows: &[Vec<Vec<Node>>]) -> String {
    let row = |cells: &[Vec<Node>], tag: &str| {
        let rendered = cells
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let align = match alignments.get(index) {
                    Some(Alignment::Left) => Some("left"),
                    Some(Alignment::Center) => Some("center"),
                    Some(Alignment::Right) => Some("right"),
                    _ => None,
                };
                let attributes: Vec<(&str, String)> =
                    align.map(|align| ("align", align.to_owned())).into_iter().collect();
                element(tag, &attributes, &render_inlines(cell, false))
            })
            .collect::<Vec<_>>()
            .join("\n");
        element("tr", &[], &format!("\n{rendered}\n"))
    };
    let mut sections = vec![element("thead", &[], &format!("\n{}\n", row(head, "th")))];
    if !rows.is_empty() {
        let body = rows.iter().map(|cells| row(cells, "td")).collect::<Vec<_>>().join("\n");
        sections.push(element("tbody", &[], &format!("\n{body}\n")));
    }
    element("table", &[], &format!("\n{}\n", sections.join("\n").trim()))
}

fn render_inlines(nodes: &[Node], in_link: bool) -> String {
    let mut html = String::new();
    let mut text = String::new();
    for node in nodes {
        if let Node::Text(run) = node {
            text.push_str(run);
            continue;
        }
        flush_text(&mut text, &mut html, in_link);
        match node {
            Node::Code(code) => html.push_str(&element("code", &[], &escape(code))),
            Node::SoftBreak => html.push('\n'),
            Node::HardBreak => html.push_str("<br />\n"),
            Node::TaskMarker { checked, .. } => {
                html.push_str(if *checked {
                    "<input checked=\"\" disabled=\"\" type=\"checkbox\">"
                } else {
                    "<input disabled=\"\" type=\"checkbox\">"
                });
                html.push(' ');
            }
            Node::Emphasis(children) => html.push_str(&element("em", &[], &render_inlines(children, in_link))),
            Node::Strong(children) => html.push_str(&element("strong", &[], &render_inlines(children, in_link))),
            Node::Strikethrough(children) => html.push_str(&element("del", &[], &render_inlines(children, in_link))),
            Node::Link { url, title, children } => {
                let mut attributes = Vec::new();
                if !is_unsafe(url) {
                    attributes.push(("href", url.clone()));
                }
                if !title.is_empty() {
                    attributes.push(("title", title.clone()));
                }
                html.push_str(&element("a", &attributes, &render_inlines(children, true)));
            }
            Node::Image { url, title, children } => {
                let mut attributes = vec![("src", if is_unsafe(url) { String::new() } else { url.clone() })];
                attributes.push(("alt", alt_text(children)));
                if !title.is_empty() {
                    attributes.push(("title", title.clone()));
                }
                html.push_str(&self_closing("img", &attributes));
            }
            Node::InlineHtml | Node::Text(_) => {}
            Node::Paragraph { .. }
            | Node::Heading { .. }
            | Node::BlockQuote(_)
            | Node::CodeBlock { .. }
            | Node::HtmlBlock
            | Node::List { .. }
            | Node::Item { .. }
            | Node::Rule
            | Node::Table { .. } => html.push_str(&render_block(node, false)),
        }
    }
    flush_text(&mut text, &mut html, in_link);
    html
}

fn flush_text(text: &mut String, html: &mut String, in_link: bool) {
    if text.is_empty() {
        return;
    }
    if in_link {
        html.push_str(&escape(text));
    } else {
        autolink(text, html);
    }
    text.clear();
}

/// The literal text under an image, which league/commonmark writes as its `alt`.
fn alt_text(nodes: &[Node]) -> String {
    let mut alt = String::new();
    for node in nodes {
        match node {
            Node::Text(text) | Node::Code(text) => alt.push_str(text),
            Node::SoftBreak | Node::HardBreak => alt.push('\n'),
            Node::Emphasis(children)
            | Node::Strong(children)
            | Node::Strikethrough(children)
            | Node::Link { children, .. }
            | Node::Image { children, .. } => alt.push_str(&alt_text(children)),
            _ => {}
        }
    }
    alt
}

fn element(tag: &str, attributes: &[(&str, String)], contents: &str) -> String {
    let attributes = attributes_html(attributes);
    format!("<{tag}{attributes}>{contents}</{tag}>")
}

fn self_closing(tag: &str, attributes: &[(&str, String)]) -> String {
    format!("<{tag}{} />", attributes_html(attributes))
}

fn attributes_html(attributes: &[(&str, String)]) -> String {
    attributes
        .iter()
        .map(|(name, value)| format!(" {name}=\"{}\"", escape(value)))
        .collect()
}

/// `RegexHelper::isLinkPotentiallyUnsafe()`.
pub(crate) fn is_unsafe(url: &str) -> bool {
    static UNSAFE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)^(?:javascript|vbscript|file|data):").expect("valid"));
    static SAFE_DATA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)^data:image/(?:png|gif|jpeg|webp)").expect("valid"));
    let url: String = url
        .chars()
        .filter(|character| !matches!(character, '\t' | '\n' | '\r'))
        .collect();
    let url = url.trim_start_matches(|character: char| character <= ' ');
    UNSAFE.is_match(url) && !SAFE_DATA.is_match(url)
}

/// `UrlEncoder::unescapeAndEncode()`: a link's destination, percent-encoded where it needs to be
/// and kept where it already is.
fn encode_url(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut encoded = String::with_capacity(url.len());
    let mut index = 0;
    for (offset, character) in url.char_indices() {
        if offset < index {
            continue;
        }
        index = offset + character.len_utf8();
        if character == '%'
            && bytes.len() > offset + 2
            && bytes[offset + 1].is_ascii_hexdigit()
            && bytes[offset + 2].is_ascii_hexdigit()
        {
            encoded.push_str(&url[offset..offset + 3]);
            index = offset + 3;
            continue;
        }
        if character.is_ascii() {
            let keep = character.is_ascii_alphanumeric() || "!#$&'()*+,-./:;=?@_~".contains(character);
            if keep {
                encoded.push(character);
            } else {
                encoded.push_str(&format!("%{:02X}", character as u32));
            }
            continue;
        }
        let mut buffer = [0; 4];
        for byte in character.encode_utf8(&mut buffer).bytes() {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// The characters a bare URL may follow: `UrlAutolinkParser::ALLOWED_AFTER`.
const fn may_precede_url(character: Option<char>) -> bool {
    matches!(
        character,
        None | Some(' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '*' | '_' | '~' | '(')
    )
}

const fn is_local_part(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | '+')
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:(?:https?|ftp)://(?:(?:(?:[_.\pL\pN-]+|%[0-9A-Fa-f]{2})+:)?(?:[_.\pL\pN-]+|%[0-9A-Fa-f]{2})+@)?|www\.)",
        r"(?:(?:(?:xn--[a-z0-9-]+\.)*xn--[a-z0-9-]+|(?:[\pL\pN\pS\pM\-_]+\.){1,127}[\pL\pN\pM]+|[a-z0-9\-_]+)\.?",
        r"|\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})",
        r"(?::[0-9]+)?",
        r"(?:/(?:[\pL\pN\-._~!$&'()*+,;=:@/]+|%[0-9A-Fa-f]{2})*)?",
        r"(?:\?(?:[\pL\pN\-._~!$&'\[\]()*+,;=:@/?]+|%[0-9A-Fa-f]{2})*)?",
        r"(?:\#(?:[\pL\pN\-._~!$&'()*+,;=:@/?]+|%[0-9A-Fa-f]{2})*)?",
    ))
    .expect("valid")
});

static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9.\-_+]+@[A-Za-z0-9\-_]+\.[A-Za-z0-9\-_.]+").expect("valid"));

static ENTITY_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&[A-Za-z0-9]+;$").expect("valid"));

/// A run of text, escaped, with GitHub's extended autolinks made links: `UrlAutolinkParser` and
/// `EmailAutolinkParser`.
fn autolink(text: &str, html: &mut String) {
    let mut previous: Option<char> = None;
    let mut offset = 0;
    while offset < text.len() {
        let rest = &text[offset..];
        if let Some((length, href, label)) = url_at(rest, previous).or_else(|| email_at(rest, previous)) {
            html.push_str(&format!("<a href=\"{}\">{}</a>", escape(&href), escape(&label)));
            previous = label.chars().last();
            offset += length;
            continue;
        }
        let character = rest.chars().next().expect("not at the end");
        push_escaped(character, html);
        previous = Some(character);
        offset += character.len_utf8();
    }
}

fn url_at(rest: &str, previous: Option<char>) -> Option<(usize, String, String)> {
    let prefixed = ["www.", "http://", "https://", "ftp://"].iter().any(|prefix| {
        rest.as_bytes()
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
    });
    if !prefixed || !may_precede_url(previous) {
        return None;
    }
    let mut url = URL
        .find(rest)?
        .as_str()
        .trim_end_matches(['?', '!', '.', ',', ':', '*', '_', '~']);
    if url.ends_with(';')
        && let Some(entity) = ENTITY_END.find(url)
        && entity.start() > 0
    {
        url = &url[..entity.start()];
    }
    if url.ends_with(')') {
        let opening = url.matches('(').count();
        let closing = url.matches(')').count();
        if closing > opening {
            url = &url[..url.len() - (closing - opening)];
        }
    }
    let href = if url.get(..4) == Some("www.") {
        format!("http://{url}")
    } else {
        url.to_owned()
    };
    Some((url.len(), href, url.to_owned()))
}

fn email_at(rest: &str, previous: Option<char>) -> Option<(usize, String, String)> {
    if previous.is_some_and(is_local_part) {
        return None;
    }
    let mut email = EMAIL.find(rest)?.as_str();
    if email.ends_with(['-', '_']) {
        return None;
    }
    email = email.strip_suffix('.').unwrap_or(email);
    Some((email.len(), format!("mailto:{email}"), email.to_owned()))
}
