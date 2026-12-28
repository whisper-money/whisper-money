//! The mails the `banking:notify-*` commands send about a bank: it is down, it can't be connected,
//! or whatever the operator wrote in a notice.
//!
//! Queued on [`crate::queue::EMAILS`] through the framework's delivery job, as every ported mail is
//! (see [`super::OnboardingImportLinkEmail`]).

use indexmap::IndexMap;
use laravel::mail::{Mailable, Message};
use serde::Serialize;

use super::markdown::{ButtonColor, MarkdownMail, escape};
use super::views::founders_signature;
use crate::config::mail::DripFrom;
use crate::locale::Translations;
use crate::models::User;
use crate::parity::PortOf;
use crate::support::html::{html_entity_decode, strip_tags};
use crate::support::strings;

/// The bank stopped answering: nothing to do but wait.
// @parity mailable:App\Mail\BankOutageEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankOutageEmail {
    pub user: User,
    #[serde(rename = "bankName")]
    pub bank_name: String,
}

impl Mailable for BankOutageEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let bank = [("bank", self.bank_name.as_str())];
        let title = lines.line_with(":bank is having a temporary problem on their side", &bank);

        Ok(MarkdownMail::new()
            .heading(&title)
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.line_with(
                "We noticed that :bank has stopped answering our requests for your transactions and balances. The failure is on the bank side, not in Whisper Money, and it affects everyone connected to :bank right now.",
                &bank,
            ))
            .line(&lines.line_with(
                "You do not need to do anything. Your connection and your consent are still valid, so there is no need to reconnect :bank — that would not help until the bank answers again.",
                &bank,
            ))
            .line(&lines.line_with(
                "All your data is safe. Nothing has been lost, and everything already in Whisper Money stays exactly as it is. Once :bank responds again, the missing transactions and balances fill in automatically.",
                &bank,
            ))
            .line(&lines.line_with(
                "You may see the connection flagged with an error in Whisper Money. That is this same problem, and retrying it will not help until :bank is back.",
                &bank,
            ))
            .line(&lines.get(
                "We are already on it, working with our banking provider and with the bank to get it fixed as soon as possible. We will let you know if we need anything from you.",
            ))
            .lines(&founders_signature(&lines))
            .into_message(Message::new().subject(title), &lines))
    }
}

/// The bank rejects every attempt to connect it.
// @parity mailable:App\Mail\BankConnectFailedEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankConnectFailedEmail {
    pub user: User,
    #[serde(rename = "bankName")]
    pub bank_name: String,
}

impl Mailable for BankConnectFailedEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let bank = [("bank", self.bank_name.as_str())];
        let title = lines.line_with(":bank cannot be connected right now, and it was not your fault", &bank);

        Ok(MarkdownMail::new()
            .heading(&title)
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.line_with(
                "You tried to connect :bank to Whisper Money and it did not work. We looked into it, and the failure is in the bank's own connection service: it rejects the request before we ever get to your accounts. It is failing for everyone who tries it, not just for you, so there was nothing you could have done differently.",
                &bank,
            ))
            .line(&lines.get(
                "There is no point trying again for now. Every attempt ends the same way until the bank fixes its side, and we would rather tell you that than let you keep trying.",
            ))
            .line(&lines.line_with(
                "We have reported it to our banking provider and we are pushing to get :bank working. As soon as it connects, we will email you so you do not have to keep checking.",
                &bank,
            ))
            .line(&lines.get(
                "In the meantime you can still track that account here: add it manually, or import a file exported from your bank. Everything else in Whisper Money works as usual.",
            ))
            .button(
                &lines.get("Add the account manually"),
                &laravel::url::to("/accounts"),
                ButtonColor::Primary,
            )
            .line(&lines.get("Sorry for the wasted time, and thank you for the patience."))
            .lines(&founders_signature(&lines))
            .into_message(Message::new().subject(title), &lines))
    }
}

/// A notice an operator wrote as Markdown, one body per locale, always including `en`.
// @parity mailable:App\Mail\BankNoticeEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankNoticeEmail {
    pub user: User,
    pub notices: IndexMap<String, String>,
}

impl BankNoticeEmail {
    /// The notice this recipient reads: their own language when the operator wrote one, and the
    /// mandatory English file otherwise.
    #[must_use]
    pub fn body(&self) -> String {
        let locale = locale_for(&self.notices, self.user.preferred_locale());

        self.notices
            .get(locale)
            .map_or_else(String::new, |notice| notice.replace(":name", &self.user.name))
    }
}

impl Mailable for BankNoticeEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = self.body();
        // The subject is the heading the notice opens with, so it is written in the same file, and
        // the same language, as the body it belongs to.
        let message = Message::new()
            .subject(subject_of(&body).unwrap_or_default())
            .reply_to(vec![DripFrom::address()]);

        let signature = founders_signature(&lines);
        // The body is the operator's own markdown, unescaped, and the text part drops the tags of
        // body and signature as one: a `<` left open in the body eats what follows it, as in PHP.
        let slot = format!(
            "{body}\n\n{}",
            signature.each_ref().map(|line| escape(line)).join("<br>\n")
        );

        Ok(MarkdownMail::new()
            .paragraph(strings::trim(&body), &body)
            .lines(&signature)
            .text_slot(html_entity_decode(&strip_tags(strings::trim(&slot))))
            .into_message(message, &lines))
    }
}

/// Which of the notices a locale reads. Shared with the command so the recipient table it prints
/// can't disagree with what goes out.
#[must_use]
pub fn locale_for<'a>(notices: &IndexMap<String, String>, locale: &'a str) -> &'a str {
    if notices.contains_key(locale) { locale } else { "en" }
}

/// The `# Heading` a notice opens with, or none when it doesn't open with one, which is what the
/// command refuses to send.
#[must_use]
pub fn subject_of(notice: &str) -> Option<String> {
    let first_line = strings::trim_start(notice).split('\n').next().unwrap_or_default();

    strings::trim(first_line)
        .strip_prefix("# ")
        .map(|heading| strings::trim(heading).to_owned())
}

impl PortOf for BankOutageEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BankOutageEmail";
}

impl PortOf for BankConnectFailedEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BankConnectFailedEmail";
}

impl PortOf for BankNoticeEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BankNoticeEmail";
}
