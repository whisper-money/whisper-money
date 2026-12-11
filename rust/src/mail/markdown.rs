//! Laravel's markdown mail as the PHP app renders it: a view inside `<x-mail::message>`, its
//! markdown turned into HTML by CommonMark (with tables), framed by the published layout
//! (`resources/views/vendor/mail/html`) and the theme's CSS inlined (`inline_css`); and the plain
//! text part from the same view through the `text` components.
//!
//! A mail builds its body with [`MarkdownMail`], one block per line of its Blade view, in the
//! view's order. Values are escaped like Blade's `{{ }}` before the markdown is read, so a name
//! that looks like markup stays text.
//!
//! Partial: no preheader and no `head` slot (no ported mail sets one yet), and only the `button`
//! and `subcopy` components; the `panel`, `table` and `medal` ones come with the mails that use them.

use laravel::mail::Message;
use pulldown_cmark::{Options, Parser, html};

use super::inline_css;
use crate::locale::Translations;

const LAYOUT: &str = include_str!("../../resources/views/mail/markdown-layout.html");
const THEME: &str = include_str!("../../../resources/views/vendor/mail/html/themes/default.css");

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

/// The body of a markdown mail, as both parts will show it.
#[derive(Clone, Debug, Default)]
pub struct MarkdownMail {
    markdown: String,
    text: String,
    subcopy: Option<(String, String)>,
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

    /// A paragraph: `{{ $line }}`.
    #[must_use]
    pub fn line(self, line: &str) -> Self {
        self.block(&escape(line), line)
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
        let document = fill(&[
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
            self.text.trim(),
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
    html::push_html(&mut out, Parser::new_ext(markdown, Options::ENABLE_TABLES));
    out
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
