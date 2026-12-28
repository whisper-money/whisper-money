//! `App\Mail\NewsletterMail`: one language version of a [`Newsletter`], personalised for one reader.

use std::sync::LazyLock;

use laravel::mail::{Mailable, Message};
use laravel::str::Uuid;
use regex::Regex;
use serde::Serialize;

use super::MarketingUnsubscribe;
use super::markdown::{self, MarkdownMail};
use crate::http::handlers::newsletter_opens;
use crate::locale::Translations;
use crate::models::{Newsletter, User};
use crate::parity::PortOf;
use crate::support::html::{html_entity_decode, strip_tags};
use crate::support::strings;

/// What `{name}` stands for in the newsletter's subject, preheader and body.
const NAME_PLACEHOLDER: &str = "{name}";

/// Not queued on its own: `SendNewsletterJob` sends it in the foreground to keep the provider's
/// message id. `user` is who `{name}` and the unsubscribe link are for; without one (the admin's
/// preview, a test send to a bare address) `{name}` takes the no-name fallback and the footer
/// keeps a placeholder link. `recipient` is the row the send is tracked on.
// @parity mailable:App\Mail\NewsletterMail
#[derive(Clone, Debug, Serialize)]
pub struct NewsletterMail {
    pub newsletter: Newsletter,
    pub locale: &'static str,
    pub user: Option<User>,
    pub recipient: Option<Uuid>,
}

impl NewsletterMail {
    #[must_use]
    pub fn new(newsletter: Newsletter, locale: &str, user: Option<User>, recipient: Option<Uuid>) -> Self {
        Self {
            newsletter,
            locale: Newsletter::locale_for(Some(locale)),
            user,
            recipient,
        }
    }

    /// The reader's name on one line, `None` when there is none to use.
    fn reader_name(&self) -> Option<String> {
        static WHITESPACE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"[\p{Z}\t\n\x0B\x0C\r\x{85}]+").expect("a valid pattern"));

        let name = self.user.as_ref().map_or("", |user| user.name.as_str());
        let name = strings::trim(&WHITESPACE.replace_all(name, " ")).to_owned();

        (!name.is_empty()).then_some(name)
    }

    /// For text escaped where it is printed (the subject, the preheader): the name as it is.
    fn personalize_plain_text(&self, text: &str) -> String {
        match self.reader_name() {
            Some(name) => text.replace(NAME_PLACEHOLDER, &name),
            None => without_placeholder(text),
        }
    }

    /// For the Markdown body: each punctuation character of the name becomes a numeric entity,
    /// which CommonMark prints back as that character but never reads as syntax, so a name like
    /// `*[x](evil)*` or `<b>` stays text.
    fn personalize_markdown(&self, markdown: &str) -> String {
        let Some(name) = self.reader_name() else {
            return without_placeholder(markdown);
        };
        let escaped: String = name
            .chars()
            .map(|character| {
                if character.is_ascii_punctuation() {
                    format!("&#{};", u32::from(character))
                } else {
                    character.to_string()
                }
            })
            .collect();

        markdown.replace(NAME_PLACEHOLDER, &escaped)
    }

    fn unsubscribe(&self) -> laravel::Result<Option<MarketingUnsubscribe>> {
        self.user
            .as_ref()
            .map(|user| MarketingUnsubscribe::for_user(user.id, self.recipient))
            .transpose()
    }
}

/// The no-name fallback, the same in both languages: the placeholder goes together with the comma
/// or space that tied it to the sentence, so "Hola {name}," reads "Hola," and "Thanks,
/// **{name}**." reads "Thanks.". PHP matches the emphasis around it with a backreference, which
/// `regex` has no use for: each of its 15 spellings is listed instead, longest first, as PCRE's
/// greedy `[*_]{0,3}` tries them.
fn without_placeholder(text: &str) -> String {
    static PATTERNS: LazyLock<(Regex, Regex)> = LazyLock::new(|| {
        let mut emphases = vec![String::new()];
        for _ in 0..3 {
            let longer: Vec<String> = emphases
                .iter()
                .filter(|emphasis| emphasis.len() == emphases.last().map_or(0, String::len))
                .flat_map(|emphasis| [format!("{emphasis}*"), format!("{emphasis}_")])
                .collect();
            emphases.extend(longer);
        }
        emphases.sort_by_key(|emphasis| std::cmp::Reverse(emphasis.len()));
        let placeholder = emphases
            .iter()
            .map(|emphasis| {
                let emphasis = regex::escape(emphasis);
                format!("{emphasis}{}{emphasis}", regex::escape(NAME_PLACEHOLDER))
            })
            .collect::<Vec<_>>()
            .join("|");

        (
            Regex::new(&format!(r"(?m)^([ \t]*)(?:{placeholder})[ \t]*,?[ \t]*")).expect("a valid pattern"),
            Regex::new(&format!(r"[ \t]*,?[ \t]*(?:{placeholder})")).expect("a valid pattern"),
        )
    });

    let (at_line_start, anywhere) = &*PATTERNS;
    let text = at_line_start.replace_all(text, "$1");

    anywhere.replace_all(&text, "").into_owned()
}

impl Mailable for NewsletterMail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.locale);
        let unsubscribe = self.unsubscribe()?;
        let mut message = Message::new()
            .from(self.newsletter.from_address())
            .reply_to(vec![self.newsletter.reply_to_address()])
            .subject(self.personalize_plain_text(self.newsletter.subject_for(self.locale)));
        if let Some(unsubscribe) = &unsubscribe {
            message = unsubscribe.headers(message);
        }

        let body = self.personalize_markdown(self.newsletter.body_for(self.locale));
        let mut slot = body.clone();
        let mut mail = MarkdownMail::new().paragraph(&body, "");
        let preheader = self
            .newsletter
            .preheader_for(self.locale)
            .map(|preheader| self.personalize_plain_text(preheader));
        // The view's `@if ($preheaderText)`: PHP reads "" and "0" as false.
        if let Some(preheader) = preheader.filter(|preheader| !matches!(preheader.as_str(), "" | "0")) {
            mail = mail.preheader_slot(&preheader);
        }
        if let Some(recipient) = self.recipient {
            let pixel = laravel::url::signed_route(newsletter_opens::show, recipient.to_string())?;
            let image = format!(
                "<img src=\"{}\" width=\"1\" height=\"1\" alt=\"\" style=\"display: block; width: 1px; height: 1px; border: 0;\">",
                markdown::escape(&pixel)
            );
            slot.push_str("\n\n");
            slot.push_str(&image);
            mail = mail.paragraph(&image, "");
        }
        // `renderText()` decodes the whole text part, so a `&#42;` the name was escaped into reads `*`.
        let mail = mail.text_slot(html_entity_decode(&strip_tags(strings::trim(&slot))));
        let mail = match &unsubscribe {
            Some(unsubscribe) => unsubscribe.footer(mail, &lines),
            None => MarketingUnsubscribe::placeholder().footer(mail, &lines),
        };

        Ok(mail.into_message(message, &lines))
    }
}

impl PortOf for NewsletterMail {
    const STORED_CLASS: &'static str = "App\\Mail\\NewsletterMail";
}

#[cfg(test)]
mod tests {
    use super::without_placeholder;

    #[test]
    fn drops_the_placeholder_with_what_tied_it_to_the_sentence() {
        assert_eq!(
            without_placeholder("Hola {name},\n\nThanks, **{name}**."),
            "Hola,\n\nThanks."
        );
        assert_eq!(without_placeholder("  _{name}_, welcome"), "  welcome");
        assert_eq!(without_placeholder("**{name}*"), "*");
    }
}
