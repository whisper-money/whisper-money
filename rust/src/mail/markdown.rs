//! Laravel's markdown mail as the PHP app renders it: a view inside `<x-mail::message>`, its
//! markdown turned into HTML by CommonMark (with tables), framed by the published layout
//! (`resources/views/mail/markdown-layout.html`) and the theme's CSS inlined (`inline_css`,
//! `resources/views/mail/theme.css`); and the plain text part from the same view through the `text`
//! components.
//!
//! A mail builds its body with [`MarkdownMail`], one block per line of its Blade view, in the
//! view's order. Values are escaped like Blade's `{{ }}` before the markdown is read, so a name
//! that looks like markup stays text.
//!
//! Partial: no `head` slot (no ported mail sets one yet), and only the `button`, `table`, `panel`,
//! `subcopy` and `medal` components.

use laravel::mail::Message;
use pulldown_cmark::{Alignment, CowStr, Event, Options, Parser, Tag, TagEnd, html};

use super::inline_css;
use crate::locale::Translations;
use crate::support::commonmark;

const LAYOUT: &str = include_str!("../../resources/views/mail/markdown-layout.html");
const THEME: &str = include_str!("../../resources/views/mail/theme.css");

/// A button's colour: `<x-mail::button :color="…">`.
#[derive(Clone, Copy, Debug)]
pub enum ButtonColor {
    Primary,
    Success,
    Error,
}

impl ButtonColor {
    const fn class(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Success => "success",
            Self::Error => "error",
        }
    }
}

/// A picture in `<x-mail::medal>`: the content ID its `<img>` names and the medal it shows.
#[derive(Clone, Copy, Debug)]
pub struct MedalCard<'a> {
    pub content_id: &'a str,
    pub name: &'a str,
}

/// The body of a markdown mail, as both parts will show it.
#[derive(Clone, Debug, Default)]
pub struct MarkdownMail {
    markdown: String,
    text: String,
    subcopy: Option<(String, String)>,
    preheader: Option<String>,
    /// The text part's body, when the view prints its slot through `strip_tags` itself.
    text_slot: Option<String>,
}

impl MarkdownMail {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `# {{ $title }}`.
    #[must_use]
    pub fn heading(self, title: &str) -> Self {
        self.block(&format!("# {}", escape(title)), &format!("# {title}"))
    }

    /// `## {{ $title }}`.
    #[must_use]
    pub fn subheading(self, title: &str) -> Self {
        self.block(&format!("## {}", escape(title)), &format!("## {title}"))
    }

    /// A paragraph: `{{ $line }}`.
    #[must_use]
    pub fn line(self, line: &str) -> Self {
        self.block(&escape(line), line)
    }

    /// One paragraph of two lines the view writes one under the other, each its own `{{ }}`.
    #[must_use]
    pub fn line_pair(self, first: &str, second: &str) -> Self {
        self.block(
            &format!("{}\n{}", escape(first), escape(second)),
            &format!("{first}\n{second}"),
        )
    }

    /// A bold line with a plain one under it, one paragraph: `**{{ $first }}**` then `{{ $second }}`.
    #[must_use]
    pub fn bold_line_pair(self, first: &str, second: &str) -> Self {
        self.block(
            &format!("**{}**\n{}", escape(first), escape(second)),
            &format!("**{first}**\n{second}"),
        )
    }

    /// A paragraph the view writes with its own markup, given as markdown and as text: what the
    /// other helpers don't cover, such as a sentence ending in a link.
    #[must_use]
    pub fn paragraph(self, markdown: &str, text: &str) -> Self {
        self.block(markdown, text)
    }

    /// A bulleted list, one `- {{ $item }}` line per item.
    #[must_use]
    pub fn bullets(self, items: &[impl AsRef<str>]) -> Self {
        let markdown: Vec<String> = items
            .iter()
            .map(|item| format!("- {}", escape(item.as_ref())))
            .collect();
        let text: Vec<String> = items.iter().map(|item| format!("- {}", item.as_ref())).collect();
        self.block(&markdown.join("\n"), &text.join("\n"))
    }

    /// `<div style="height: {{ $height }}"></div>`: blank space the HTML part keeps and the text
    /// part's `strip_tags` drops.
    #[must_use]
    pub fn spacer(mut self, height: &str) -> Self {
        self.markdown
            .push_str(&format!("<div style=\"height: {height}\"></div>\n\n"));
        self
    }

    /// One paragraph of several lines, each but the last ending in `<br>`, like a signature.
    #[must_use]
    pub fn lines(self, lines: &[impl AsRef<str>]) -> Self {
        let lines: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
        let escaped: Vec<String> = lines.iter().map(|line| escape(line)).collect();
        self.block(&escaped.join("<br>\n"), &lines.join("\n"))
    }

    /// `<x-mail::button :url="$url" :color="$color">{{ $label }}</x-mail::button>`.
    #[must_use]
    pub fn button(self, label: &str, url: &str, color: ButtonColor) -> Self {
        let html = format!(
            "<table class=\"action\" align=\"center\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\">\n<tr>\n<td align=\"center\">\n<table width=\"100%\" border=\"0\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\">\n<tr>\n<td align=\"center\">\n<table border=\"0\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\">\n<tr>\n<td>\n<a href=\"{}\" class=\"button button-{}\" target=\"_blank\" rel=\"noopener\">{}</a>\n</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
            escape(url),
            color.class(),
            escape(label),
        );
        self.block(&html, &format!("{label}: {url}"))
    }

    /// The hidden line an inbox shows before the mail is opened: a `display:none` `<div>` at the top
    /// of the view, its text escaped like `{{ }}`; the text part shows the line alone.
    #[must_use]
    pub fn preheader(self, text: &str) -> Self {
        let div = |text: &str| {
            format!(
                "<div style=\"display:none;font-size:1px;line-height:1px;max-height:0;max-width:0;opacity:0;overflow:hidden;\">{text}</div>"
            )
        };
        self.block(&div(&escape(text)), text)
    }

    /// `<x-slot:preheader>`: the layout's own preview line, first in the body and padded so the
    /// inbox shows nothing of the email's first lines after it. The text part leaves it out.
    #[must_use]
    pub fn preheader_slot(mut self, text: &str) -> Self {
        self.preheader = Some(text.to_owned());
        self
    }

    /// The text part's body as given, instead of the blocks' text: `strip_tags($slot)` of a slot
    /// written in markdown and HTML, which Blade trims before the tags go, so a space a stripped
    /// tag leaves at either end stays.
    #[must_use]
    pub fn text_slot(mut self, text: String) -> Self {
        self.text_slot = Some(text);
        self
    }

    /// `<x-mail::panel>`: its content given as markdown (cells already escaped) and as text.
    #[must_use]
    pub fn panel(self, markdown: &str, text: &str) -> Self {
        let html = format!(
            "<table class=\"panel\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\">\n<tr>\n<td class=\"panel-content\">\n<table width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\">\n<tr>\n<td class=\"panel-item\">\n{}\n</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
            to_html(markdown)
        );
        self.block(&html, text)
    }

    /// `<x-mail::table>`: a markdown table, its rows given as markdown (cells already escaped) and
    /// as text.
    #[must_use]
    pub fn table(self, markdown: &[String], text: &[String]) -> Self {
        let html = format!("<div class=\"table\">\n{}\n</div>", to_html(&markdown.join("\n")));
        self.block(&html, &text.join("\n"))
    }

    /// `<x-mail::medal :lines="$lines" />`: the medals that have a picture, two to a row at the same
    /// width, a lone one centred; nothing at all without a picture. The text part leaves them out:
    /// the list under them names every medal.
    #[must_use]
    pub fn medals(self, cards: &[MedalCard<'_>]) -> Self {
        if cards.is_empty() {
            return self.block("", "");
        }

        let alone = cards.len() == 1;
        let rows: Vec<&[MedalCard<'_>]> = cards.chunks(2).collect();
        let mut html = String::from(
            "<table class=\"medals\" align=\"center\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\" style=\"margin: 8px 0 4px;\">\n",
        );
        for (row_index, row) in rows.iter().enumerate() {
            let last_row = row_index + 1 == rows.len();
            html.push_str("<tr>\n");
            for (cell_index, card) in row.iter().enumerate() {
                let width = if alone { "100%" } else { "50%" };
                let gutter = match (alone, cell_index) {
                    (true, _) => "",
                    (false, 0) => " padding-right: 13px;",
                    (false, _) => " padding-left: 13px;",
                };
                let bottom = if last_row { "" } else { " padding-bottom: 20px;" };
                html.push_str(&format!(
                    "<td class=\"medal-cell\" valign=\"top\" align=\"{}\" width=\"{width}\" style=\"width: {width};{gutter}{bottom}\">\n<img src=\"cid:{}\" alt=\"{}\" width=\"240\" style=\"display: block; width: 240px; max-width: 100%; height: auto; border: 1px solid #e4e4e7; border-radius: 4px;{}\">\n</td>\n",
                    if alone { "center" } else { "left" },
                    escape(card.content_id),
                    escape(card.name),
                    if alone { " margin: 0 auto;" } else { "" },
                ));
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</table>");

        self.block(&html, "")
    }

    /// `<x-mail::subcopy>` in the body, its content given as markdown and as text.
    #[must_use]
    pub fn subcopy_in_body(self, markdown: &str, text: &str) -> Self {
        self.block(&subcopy(markdown), text)
    }

    /// `<x-slot:subcopy>`: the subcopy the layout puts under the body.
    #[must_use]
    pub fn subcopy_slot(mut self, markdown: &str, text: &str) -> Self {
        self.subcopy = Some((markdown.to_owned(), text.to_owned()));
        self
    }

    fn block(mut self, markdown: &str, text: &str) -> Self {
        self.markdown.push_str(markdown);
        self.markdown.push_str("\n\n");
        self.text.push_str(text);
        self.text.push_str("\n\n");
        self
    }

    /// The HTML part: `Markdown::render()`.
    #[must_use]
    pub fn html(&self, lines: &Translations) -> String {
        let config = laravel::config();
        let footer = to_html(&escape(&footer(lines)));
        let subcopy = self
            .subcopy
            .as_ref()
            .map(|(markdown, _)| subcopy(markdown))
            .unwrap_or_default();
        let preheader = self.preheader.as_deref().map_or_else(String::new, |text| {
            format!(
                "\n<div style=\"display: none; max-height: 0; overflow: hidden; mso-hide: all; font-size: 1px; line-height: 1px; color: transparent; opacity: 0;\">{}{}</div>\n",
                escape(text),
                "&#847;&zwnj;&nbsp;".repeat(60),
            )
        });
        let document = fill(&[
            ("preheader", &preheader),
            ("app_name", &escape(&config.app.name)),
            ("app_url", &escape(&config.app.url)),
            ("body", &to_html(&self.markdown)),
            ("subcopy", &subcopy),
            ("footer", &footer),
        ]);

        inline_css::inline(&document, THEME)
    }

    /// The text part: `Markdown::renderText()`, runs of line breaks shortened to one blank line.
    #[must_use]
    pub fn text(&self, lines: &Translations) -> String {
        let config = laravel::config();
        let subcopy = self
            .subcopy
            .as_ref()
            .map(|(_, text)| format!("\n\n{text}"))
            .unwrap_or_default();
        let text = format!(
            "{}: {}\n\n{}\n{subcopy}\n\n{}\n",
            config.app.name,
            config.app.url,
            self.text_slot.as_deref().unwrap_or_else(|| self.text.trim()),
            footer(lines),
        );

        collapse_line_breaks(&text)
    }

    /// Both parts on a message.
    pub fn into_message(self, message: Message, lines: &Translations) -> Message {
        message.html(self.html(lines)).text(self.text(lines))
    }
}

/// Blade's `{{ }}`: `htmlspecialchars` with quotes.
#[must_use]
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            _ => out.push(character),
        }
    }
    out
}

/// `Illuminate\Mail\Markdown::parse()`.
fn to_html(markdown: &str) -> String {
    let mut out = String::new();
    html::push_html(
        &mut out,
        as_league_tables(without_unsafe_links(Parser::new_ext(markdown, Options::ENABLE_TABLES))),
    );
    out
}

/// `allow_unsafe_links: false`, as Laravel configures CommonMark: a link to a `javascript:`,
/// `vbscript:`, `file:` or `data:` URL keeps its text but loses its `href`, and such an image its
/// `src`. A `data:` image in PNG, GIF, JPEG or WebP is safe.
fn without_unsafe_links<'a>(events: impl Iterator<Item = Event<'a>>) -> impl Iterator<Item = Event<'a>> {
    let mut unsafe_links: Vec<bool> = Vec::new();
    events.map(move |event| match event {
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let unsafe_link = commonmark::is_unsafe(&dest_url);
            unsafe_links.push(unsafe_link);
            if unsafe_link {
                let title = if title.is_empty() {
                    String::new()
                } else {
                    format!(" title=\"{}\"", commonmark::escape(&title))
                };
                Event::InlineHtml(CowStr::from(format!("<a{title}>")))
            } else {
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                })
            }
        }
        Event::End(TagEnd::Link) if unsafe_links.pop() == Some(true) => Event::InlineHtml(CowStr::from("</a>")),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) if commonmark::is_unsafe(&dest_url) => Event::Start(Tag::Image {
            link_type,
            dest_url: CowStr::from(""),
            title,
            id,
        }),
        other => other,
    })
}

/// The table tags as `league/commonmark` writes them, one per line with `align` attributes, where
/// pulldown-cmark writes them inline with `style`.
fn as_league_tables<'a>(events: impl Iterator<Item = Event<'a>>) -> impl Iterator<Item = Event<'a>> {
    let mut alignments: Vec<Alignment> = Vec::new();
    let (mut in_head, mut has_body, mut column) = (false, false, 0);

    events.map(move |event| {
        let tag = match &event {
            Event::Start(Tag::Table(aligned)) => {
                alignments.clone_from(aligned);
                has_body = false;
                "<table>\n".to_owned()
            }
            Event::End(TagEnd::Table) if has_body => "</tbody>\n</table>\n".to_owned(),
            Event::End(TagEnd::Table) => "</table>\n".to_owned(),
            Event::Start(Tag::TableHead) => {
                (in_head, column) = (true, 0);
                "<thead>\n<tr>\n".to_owned()
            }
            Event::End(TagEnd::TableHead) => {
                in_head = false;
                "</tr>\n</thead>\n".to_owned()
            }
            Event::Start(Tag::TableRow) => {
                column = 0;
                let body = if has_body { "" } else { "<tbody>\n" };
                has_body = true;
                format!("{body}<tr>\n")
            }
            Event::End(TagEnd::TableRow) => "</tr>\n".to_owned(),
            Event::Start(Tag::TableCell) => {
                let align = match alignments.get(column) {
                    Some(Alignment::Left) => " align=\"left\"",
                    Some(Alignment::Center) => " align=\"center\"",
                    Some(Alignment::Right) => " align=\"right\"",
                    _ => "",
                };
                column += 1;
                format!("<{}{align}>", if in_head { "th" } else { "td" })
            }
            Event::End(TagEnd::TableCell) => format!("</{}>\n", if in_head { "th" } else { "td" }),
            _ => return event,
        };

        Event::Html(CowStr::from(tag))
    })
}

fn subcopy(markdown: &str) -> String {
    format!(
        "<table class=\"subcopy\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" role=\"presentation\">\n<tr>\n<td>\n{}\n</td>\n</tr>\n</table>",
        to_html(markdown),
    )
}

/// `© {{ date('Y') }} {{ config('app.name') }}. {{ __('All rights reserved.') }}`.
fn footer(lines: &Translations) -> String {
    format!(
        "© {} {}. {}",
        laravel::now().date().year(),
        laravel::config().app.name,
        lines.get("All rights reserved."),
    )
}

/// The layout with each `{name}` replaced, in one pass so a value is never read as a placeholder.
fn fill(values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(LAYOUT.len());
    let mut rest = LAYOUT;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let value = rest[1..].find('}').and_then(|end| {
            values
                .iter()
                .find(|(name, _)| *name == &rest[1..=end])
                .map(|(_, v)| (*v, end))
        });
        match value {
            Some((value, end)) => {
                out.push_str(value);
                rest = &rest[end + 2..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn collapse_line_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut breaks = 0;
    for character in text.chars() {
        if matches!(character, '\n' | '\r') {
            breaks += 1;
            continue;
        }
        match breaks {
            0 => {}
            1 => out.push('\n'),
            _ => out.push_str("\n\n"),
        }
        breaks = 0;
        out.push(character);
    }
    out.push_str(match breaks {
        0 => "",
        1 => "\n",
        _ => "\n\n",
    });
    out
}
