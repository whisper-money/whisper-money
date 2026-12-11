//! The mailables the PHP app sends (`app/Mail`), each with the PHP class it ports.
//!
//! Partial, like [`crate::notifications`]: their mail is plain text. PHP renders them in Laravel's
//! markdown mail layout (the `<x-mail::message>` components), which comes with the mail tasks (E2).

use laravel::mail::{Mailable, Message};
use laravel::time::ToSpan;
use serde::Serialize;

use crate::http::handlers::onboarding::import_link;
use crate::locale::Translations;
use crate::models::{Account, User};
use crate::parity::PortOf;

/// The link someone on a phone asked for, to finish importing their history from a computer:
/// `App\Mail\OnboardingImportLinkEmail`. Signed when it is built, and good for
/// [`Self::LINK_LIFETIME_DAYS`]; it names the account, never the user.
///
/// Partial: plain text, and the queued job has the framework's retries rather than PHP's `tries`,
/// `backoff` and `RateLimited('emails')` middleware. TODO(E2).
// @parity mailable:App\Mail\OnboardingImportLinkEmail partial
#[derive(Clone, Debug, Serialize)]
pub struct OnboardingImportLinkEmail {
    pub user: User,
    pub account: Account,
    #[serde(skip)]
    url: String,
}

impl OnboardingImportLinkEmail {
    /// How long the link keeps working.
    pub const LINK_LIFETIME_DAYS: i64 = 7;

    /// # Errors
    ///
    /// Fails when the link can't be signed (no `APP_KEY`).
    pub fn new(user: User, account: Account) -> laravel::Result<Self> {
        let url = laravel::url::temporary_signed_route(
            import_link::show,
            Self::LINK_LIFETIME_DAYS.days(),
            [("account", account.id.to_string())],
        )?;

        Ok(Self { user, account, url })
    }

    /// The signed link back to the import.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Mailable for OnboardingImportLinkEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());

        Ok(Message::new().subject(lines.get("Import your history from your computer")).text(format!(
            "{}\n\n{}\n\n{}\n\n{}: {}\n\n{}\n\n{}\n{}\n{}\n",
            lines.get("Import your history from your computer"),
            lines.get("Hi :name,").replace(":name", &self.user.name),
            lines.get("Here is the link you asked for. Open it on your computer, download your transactions from your bank's website, and drop the file in. We take you straight back to the account you were importing into."),
            lines.get("Import my transactions"),
            self.url,
            lines
                .get("The link works for :days days and only for you: you may be asked to log in first.")
                .replace(":days", &Self::LINK_LIFETIME_DAYS.to_string()),
            lines.get("Best,"),
            lines.get("Álvaro & Víctor"),
            lines.get("Founders of Whisper Money"),
        )))
    }
}

impl PortOf for OnboardingImportLinkEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\OnboardingImportLinkEmail";
}
