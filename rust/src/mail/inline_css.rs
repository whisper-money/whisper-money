//! The theme's CSS moved into `style` attributes, as `TijsVerkoyen\CssToInlineStyles` does it for
//! Laravel's markdown mail, and the document written back as libxml's `saveHTML` writes it, so a
//! mail comes out byte for byte as PHP's.
//!
//! It covers what the theme and the layout use: the rules of one stylesheet, selectors made of
//! compounds (`tag`, `*`, `.class`, `:not(tag)`, `:last-of-type`) joined by the descendant
//! combinator, and a document whose tags are balanced. A rule with any other selector is skipped,
//! as PHP skips one its XPath converter rejects. `@media` blocks are dropped, as in PHP.

/// Tags written without a closing tag.
const VOID: &[&str] = &["area", "base", "br", "col", "hr", "img", "input", "link", "meta", "wbr"];
/// The elements libxml's HTML writer treats as inline, which it never breaks lines around.
const INLINE: &[&str] = &[
    "a", "abbr", "acronym", "applet", "b", "basefont", "bdo", "big", "br", "button", "cite", "code", "dfn", "em",
    "font", "i", "iframe", "img", "input", "kbd", "label", "map", "object", "q", "s", "samp", "select", "small",
    "span", "strike", "strong", "sub", "sup", "textarea", "tt", "u", "var",
];
/// Tags whose content is written as it is.
const RAW_TEXT: &[&str] = &["script", "style", "title"];
/// The pseudo-classes PHP's specificity counts with the classes.
const PSEUDO_CLASSES: &[&str] = &[
    "link",
    "visited",
    "active",
    "hover",
    "focus",
    "lang",
    "target",
    "enabled",
    "disabled",
    "checked",
    "indeterminate",
    "root",
    "nth-child",
    "nth-last-child",
    "nth-of-type",
    "nth-last-of-type",
    "first-child",
    "last-child",
    "first-of-type",
    "last-of-type",
    "only-child",
    "only-of-type",
    "empty",
    "contains",
];
const PSEUDO_ELEMENTS: &[&str] = &["after", "before", "first-letter", "first-line", "selection"];

/// `html` with the rules of `css` inlined on the elements they match.
pub fn inline(html: &str, css: &str) -> String {
    let mut document = Document::parse(html);
    let mut rules = parse_rules(css);
    rules.sort_by(|a, b| a.specificity.cmp(&b.specificity).then(a.order.cmp(&b.order)));

    let mut applied: Vec<Option<Vec<Property>>> = vec![None; document.nodes.len()];
    for rule in &rules {
        for (id, properties) in applied.iter_mut().enumerate() {
            if document.matches(id, &rule.selector) {
                merge(properties.get_or_insert_with(Vec::new), &rule.properties);
            }
        }
    }
    for (id, properties) in applied.into_iter().enumerate() {
        if let Some(properties) = properties {
            document.set_style(id, properties);
        }
    }

    document.to_html()
}

#[derive(Clone, Debug)]
struct Property {
    name: String,
    value: String,
    specificity: Specificity,
}

impl Property {
    fn important(&self) -> bool {
        self.value.to_ascii_lowercase().contains("!important")
    }
}

/// `(ids, classes, elements)`, counted as PHP's `calculateSpecificityBasedOnASelector` counts them.
type Specificity = (usize, usize, usize);

struct Rule {
    selector: Vec<Compound>,
    properties: Vec<Property>,
    specificity: Specificity,
    order: usize,
}

#[derive(Default)]
struct Compound {
    tag: Option<String>,
    classes: Vec<String>,
    not_tags: Vec<String>,
    last_of_type: bool,
}

/// `calculatePropertiesToBeApplied`: a later rule wins unless it loses on `!important`, and the
/// property it overrides moves to the end.
fn merge(applied: &mut Vec<Property>, properties: &[Property]) {
    for property in properties {
        if let Some(index) = applied.iter().position(|existing| existing.name == property.name) {
            let existing = &applied[index];
            if existing.important() && !property.important() {
                continue;
            }
            let overrule =
                (!existing.important() && property.important()) || existing.specificity <= property.specificity;
            if overrule {
                applied.remove(index);
                applied.push(property.clone());
            }
        } else {
            applied.push(property.clone());
        }
    }
}

fn parse_rules(css: &str) -> Vec<Rule> {
    let css = cleanup(&strip_media(css));
    let mut rules = Vec::new();

    for (index, block) in css.split('}').enumerate() {
        let Some((selectors, body)) = cleanup(block)
            .split_once('{')
            .map(|(s, b)| (s.to_owned(), b.to_owned()))
        else {
            continue;
        };
        for selector in selectors.trim().split(',').map(str::trim) {
            let specificity = specificity(selector);
            let Some(compounds) = parse_selector(selector) else {
                continue;
            };
            rules.push(Rule {
                selector: compounds,
                properties: parse_properties(&body, specificity),
                specificity,
                order: index + 1,
            });
        }
    }

    rules
}

/// The `style` attribute's declarations, as `splitIntoSeparateProperties` and
/// `convertArrayToObjects` read them.
fn parse_properties(declarations: &str, specificity: Specificity) -> Vec<Property> {
    cleanup(declarations)
        .trim_end_matches(';')
        .split(';')
        .filter_map(|declaration| {
            let (name, value) = declaration.trim().split_once(':')?;
            let value = value.trim();
            (!value.is_empty()).then(|| Property {
                name: name.trim().to_owned(),
                value: value.to_owned(),
                specificity,
            })
        })
        .collect()
}

/// PHP's `cleanup`: one line, single quotes, no comments, single spaces.
fn cleanup(css: &str) -> String {
    let mut text = css.replace(['\r', '\n'], "").replace('\t', " ").replace('"', "'");
    while let Some(start) = text.find("/*") {
        let Some(end) = text[start + 2..].find("*/") else { break };
        text.replace_range(start..start + 2 + end + 2, "");
    }
    let mut collapsed = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_whitespace() && collapsed.ends_with(char::is_whitespace) {
            continue;
        }
        collapsed.push(if character.is_whitespace() { ' ' } else { character });
    }
    collapsed.trim().to_owned()
}

/// Drops each `@media … { … }` block, braces balanced.
fn strip_media(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("@media ") {
        out.push_str(&rest[..start]);
        let mut depth = 0;
        let mut end = rest.len();
        for (offset, character) in rest[start..].char_indices() {
            match character {
                '{' => depth += 1,
                '}' if depth == 1 => {
                    end = start + offset + 1;
                    break;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn specificity(selector: &str) -> Specificity {
    let bytes = selector.as_bytes();
    let word = |at: usize| bytes.get(at).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let ids = selector.matches('#').count();
    let mut classes = 0;
    let mut elements = 0;

    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'.' | b'[' if word(index + 1) => classes += 1,
            b':' => {
                let rest = &selector[index + 1..];
                if PSEUDO_CLASSES.iter().any(|name| rest.starts_with(name)) {
                    classes += 1;
                } else if PSEUDO_ELEMENTS
                    .iter()
                    .any(|name| rest.starts_with(name) || rest.strip_prefix(':').is_some_and(|r| r.starts_with(name)))
                    && bytes.get(index.wrapping_sub(1)) != Some(&b':')
                {
                    elements += 1;
                }
            }
            _ => {}
        }
        let starts_element = index == 0 || matches!(bytes[index - 1], b' ' | b'+' | b'>' | b'~');
        if word(index) && starts_element {
            elements += 1;
        }
    }

    (ids, classes, elements)
}

fn parse_selector(selector: &str) -> Option<Vec<Compound>> {
    selector.split_whitespace().map(parse_compound).collect()
}

fn parse_compound(text: &str) -> Option<Compound> {
    let mut compound = Compound::default();
    let name_end = text.find(['.', ':']).unwrap_or(text.len());
    match &text[..name_end] {
        "" | "*" => {}
        name if name.chars().all(|c| c.is_ascii_alphanumeric()) => compound.tag = Some(name.to_ascii_lowercase()),
        _ => return None,
    }

    let mut rest = &text[name_end..];
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('.') {
            let end = after.find(['.', ':']).unwrap_or(after.len());
            compound.classes.push(after[..end].to_owned());
            rest = &after[end..];
        } else if let Some(after) = rest.strip_prefix(":not(") {
            let end = after.find(')')?;
            compound.not_tags.push(after[..end].to_ascii_lowercase());
            rest = &after[end + 1..];
        } else {
            rest = rest.strip_prefix(":last-of-type")?;
            compound.last_of_type = true;
        }
    }

    Some(compound)
}

enum Node {
    Element {
        name: String,
        attributes: Vec<(String, Option<String>)>,
        children: Vec<usize>,
        parent: Option<usize>,
    },
    Text(String),
    Raw(String),
}

/// The parsed document: nodes in an arena, `roots` at the top level.
struct Document {
    nodes: Vec<Node>,
    roots: Vec<usize>,
}

impl Document {
    fn parse(html: &str) -> Self {
        let mut document = Self {
            nodes: Vec::new(),
            roots: Vec::new(),
        };
        let mut open: Vec<usize> = Vec::new();
        let mut rest = html;

        while !rest.is_empty() {
            let (node, consumed) = if rest.starts_with("<!") {
                let end = if rest.starts_with("<!--") {
                    rest.find("-->").map_or(rest.len(), |at| at + 3)
                } else {
                    rest.find('>').map_or(rest.len(), |at| at + 1)
                };
                (Some(Node::Raw(rest[..end].to_owned())), end)
            } else if let Some(after) = rest.strip_prefix("</") {
                let end = after.find('>').map_or(rest.len(), |at| at + 3);
                let name = after[..end - 3].trim().to_ascii_lowercase();
                if let Some(depth) = open.iter().rposition(|&id| document.name(id) == Some(name.as_str())) {
                    open.truncate(depth);
                }
                (None, end)
            } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let (name, attributes, end) = parse_tag(rest);
                let parent = open.last().copied();
                let id = document.push(
                    Node::Element {
                        name: name.clone(),
                        attributes,
                        children: Vec::new(),
                        parent,
                    },
                    parent,
                );
                let mut consumed = end;
                if RAW_TEXT.contains(&name.as_str()) {
                    let closing = format!("</{name}");
                    let content_end = rest[end..]
                        .to_ascii_lowercase()
                        .find(&closing)
                        .map_or(rest.len(), |at| end + at);
                    let content = &rest[end..content_end];
                    let text = if name == "title" {
                        Node::Text(decode(content))
                    } else {
                        Node::Raw(content.to_owned())
                    };
                    document.push(text, Some(id));
                    consumed = rest[content_end..]
                        .find('>')
                        .map_or(rest.len(), |at| content_end + at + 1);
                } else if !VOID.contains(&name.as_str()) {
                    open.push(id);
                }
                (None, consumed)
            } else {
                let first = rest.chars().next().map_or(1, char::len_utf8);
                let end = rest[first..].find('<').map_or(rest.len(), |at| at + first);
                (Some(Node::Text(decode(&rest[..end]))), end)
            };

            if let Some(node) = node {
                document.push(node, open.last().copied());
            }
            rest = &rest[consumed..];
        }

        document
    }

    fn push(&mut self, node: Node, parent: Option<usize>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(node);
        match parent {
            Some(parent) => {
                if let Node::Element { children, .. } = &mut self.nodes[parent] {
                    children.push(id);
                }
            }
            None => self.roots.push(id),
        }
        id
    }

    fn name(&self, id: usize) -> Option<&str> {
        match &self.nodes[id] {
            Node::Element { name, .. } => Some(name),
            _ => None,
        }
    }

    fn parent(&self, id: usize) -> Option<usize> {
        match &self.nodes[id] {
            Node::Element { parent, .. } => *parent,
            _ => None,
        }
    }

    fn attribute(&self, id: usize, wanted: &str) -> Option<&str> {
        match &self.nodes[id] {
            Node::Element { attributes, .. } => attributes
                .iter()
                .find(|(name, _)| name == wanted)
                .and_then(|(_, value)| value.as_deref()),
            _ => None,
        }
    }

    /// Whether the element matches the selector, its last compound first and each earlier one on
    /// an ancestor.
    fn matches(&self, id: usize, selector: &[Compound]) -> bool {
        let Some((last, ancestors)) = selector.split_last() else {
            return false;
        };
        if !self.matches_compound(id, last) {
            return false;
        }
        let mut candidate = self.parent(id);
        let mut remaining = ancestors;
        while let Some((compound, earlier)) = remaining.split_last() {
            loop {
                let Some(ancestor) = candidate else {
                    return false;
                };
                candidate = self.parent(ancestor);
                if self.matches_compound(ancestor, compound) {
                    break;
                }
            }
            remaining = earlier;
        }
        true
    }

    fn matches_compound(&self, id: usize, compound: &Compound) -> bool {
        let Some(name) = self.name(id) else {
            return false;
        };
        let classes = self.attribute(id, "class").unwrap_or_default();
        compound.tag.as_deref().is_none_or(|tag| tag == name)
            && compound
                .classes
                .iter()
                .all(|class| classes.split_ascii_whitespace().any(|own| own == class))
            && !compound.not_tags.iter().any(|tag| tag == name)
            && (!compound.last_of_type || self.is_last_of_type(id, name))
    }

    fn is_last_of_type(&self, id: usize, name: &str) -> bool {
        let siblings = match self.parent(id) {
            Some(parent) => match &self.nodes[parent] {
                Node::Element { children, .. } => children.as_slice(),
                _ => return false,
            },
            None => self.roots.as_slice(),
        };
        siblings.iter().rev().find(|&&sibling| self.name(sibling) == Some(name)) == Some(&id)
    }

    /// `inlineCssOnElement`: the rules' properties the element's own `style` doesn't set, then its own.
    fn set_style(&mut self, id: usize, mut properties: Vec<Property>) {
        let own = parse_properties(self.attribute(id, "style").unwrap_or_default(), (0, 0, 0));
        properties.retain(|property| !own.iter().any(|mine| mine.name == property.name));
        properties.extend(own);
        let style = properties
            .iter()
            .map(|property| format!("{}: {};", property.name, property.value))
            .collect::<Vec<_>>()
            .join(" ");

        if let Node::Element { attributes, .. } = &mut self.nodes[id] {
            match attributes.iter_mut().find(|(name, _)| name == "style") {
                Some((_, value)) => *value = Some(style),
                None => attributes.push(("style".to_owned(), Some(style))),
            }
        }
    }

    /// The doctype, a line break and the `html` element, as `getHtmlFromDocument` writes them.
    fn to_html(&self) -> String {
        let mut doctype = String::new();
        let mut html = String::new();
        for &root in &self.roots {
            match &self.nodes[root] {
                Node::Raw(raw) if raw.starts_with("<!DOCTYPE") || raw.starts_with("<!doctype") => doctype.push_str(raw),
                Node::Element { .. } => self.write(root, &mut html),
                _ => {}
            }
        }
        format!("{}\n{}", doctype.trim(), html.trim())
    }

    fn write(&self, id: usize, out: &mut String) {
        match &self.nodes[id] {
            Node::Text(text) => out.push_str(&escape(text, false)),
            Node::Raw(raw) => out.push_str(raw),
            Node::Element {
                name,
                attributes,
                children,
                ..
            } => {
                out.push('<');
                out.push_str(name);
                for (attribute, value) in attributes {
                    out.push(' ');
                    out.push_str(attribute);
                    if let Some(value) = value {
                        out.push_str("=\"");
                        out.push_str(&escape(value, true));
                        out.push('"');
                    }
                }
                out.push('>');
                if VOID.contains(&name.as_str()) {
                    return;
                }
                // `htmlNodeDumpFormatOutput()`: a block element with several children breaks the
                // line after its start tag when the first is an element, and before its end tag
                // when the last is (`p`, `pre` and `param` never do).
                let breaks = children.len() > 1 && !INLINE.contains(&name.as_str()) && !name.starts_with('p');
                let is_element = |child: Option<&usize>| {
                    child.is_some_and(|&child| matches!(self.nodes[child], Node::Element { .. }))
                };
                if breaks && is_element(children.first()) {
                    out.push('\n');
                }
                for &child in children {
                    self.write(child, out);
                }
                if breaks && is_element(children.last()) {
                    out.push('\n');
                }
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
        }
    }
}

/// The tag at the start of `text`: its name, its attributes and where it ends.
fn parse_tag(text: &str) -> (String, Vec<(String, Option<String>)>, usize) {
    let bytes = text.as_bytes();
    let mut at = 1;
    while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'-') {
        at += 1;
    }
    let name = text[1..at].to_ascii_lowercase();
    let mut attributes = Vec::new();

    loop {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'/') {
            at += 1;
        }
        if at >= bytes.len() || bytes[at] == b'>' {
            return (name, attributes, (at + 1).min(bytes.len()));
        }
        let start = at;
        while at < bytes.len() && !matches!(bytes[at], b'=' | b'>' | b'/') && !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let attribute = text[start..at].to_ascii_lowercase();
        if bytes.get(at) != Some(&b'=') {
            attributes.push((attribute, None));
            continue;
        }
        at += 1;
        let value = match bytes.get(at) {
            Some(&quote @ (b'"' | b'\'')) => {
                let end = text[at + 1..]
                    .find(char::from(quote))
                    .map_or(bytes.len(), |end| at + 1 + end);
                let value = &text[at + 1..end];
                at = (end + 1).min(bytes.len());
                value
            }
            _ => {
                let start = at;
                while at < bytes.len() && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>' {
                    at += 1;
                }
                &text[start..at]
            }
        };
        attributes.push((attribute, Some(decode(value))));
    }
}

/// The text with its character references read: the named ones mail markup uses, and numeric ones.
pub(crate) fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest.find(';').filter(|&end| end <= 10).and_then(|end| {
            let character = match &rest[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "zwnj" => '\u{200c}',
                "copy" => '©',
                entity => {
                    let number = entity.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((character, end))
        });
        match decoded {
            Some((character, end)) => {
                out.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// libxml's escaping: `&`, `<` and `>` everywhere, `"` in attributes, and a no-break space as
/// `&nbsp;`.
fn escape(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            _ => out.push(character),
        }
    }
    out
}
