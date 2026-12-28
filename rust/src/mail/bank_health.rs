//! The alert `banking:health --email` sends the owners. In English: it is ours, not a reader's.

use laravel::mail::{Mailable, Message};
use serde::Serialize;

use super::markdown::MarkdownMail;
use crate::locale::Translations;
use crate::parity::PortOf;

/// A bank that is broken for everyone who uses it, why we say so, and the command that tells them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BrokenBank {
    pub display_name: String,
    pub reason: String,
    pub notify_command: String,
}

// @parity mailable:App\Mail\BankHealthAlertEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankHealthAlertEmail {
    pub banks: Vec<BrokenBank>,
    /// Days before the same bank is reported again.
    #[serde(rename = "repeatAfterDays")]
    pub repeat_after_days: i64,
    /// Too many banks at once to blame the banks.
    #[serde(rename = "looksLikeProviderOutage")]
    pub looks_like_provider_outage: bool,
}

impl Mailable for BankHealthAlertEmail {
    fn build(&self) -> laravel::Result<Message> {
        let count = self.banks.len();
        let subject = match self.banks.as_slice() {
            [bank] => format!("Bank connection alert: {} is broken for everyone", bank.display_name),
            _ => format!("Bank connection alert: {count} banks are broken for everyone"),
        };
        let intro = "Nothing is getting through to the bank(s) below, so nobody using them is getting\n\
                     data — the line under each one says how we know. Each has a command that tells its\n\
                     users, ready to paste; it runs as a dry run, so it only lists who would be\n\
                     emailed. Drop `--dry-run` from the end to actually send it, and it will ask for\n\
                     confirmation first.";
        let mut mail = MarkdownMail::new()
            .heading(&format!("{count} bank(s) broken for everyone"))
            .paragraph(intro, intro);
        if self.looks_like_provider_outage {
            let provider = "**Check Enable Banking first.** This is most of the banks we have a live\n\
                            connection to, which one bank being down cannot explain. If the provider is the\n\
                            one that is failing, every command below would tell those users something untrue\n\
                            about their own bank.";
            mail = mail.paragraph(provider, provider);
        }
        for bank in &self.banks {
            // In a code block, so the operator pastes the command as it is.
            let command = format!("```\n{} --dry-run\n```", bank.notify_command);
            mail = mail
                .subheading(&bank.display_name)
                .line(&bank.reason)
                .paragraph(&command, &command);
        }
        let closing = format!(
            "These bank(s) will not be reported again for {} day(s), whether or not you send anything.\n\
             Run `whisper-money banking:health` for the full table, including the banks that are only partly broken.",
            self.repeat_after_days
        );

        Ok(mail
            .paragraph(&closing, &closing)
            .lines(&["Thanks,", &laravel::config().app.name])
            .into_message(Message::new().subject(subject), &Translations::of("en")))
    }
}

impl PortOf for BankHealthAlertEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BankHealthAlertEmail";
}
