use laravel::mail::Address;
use laravel::model::{Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};

use crate::config::mail::{DEFAULT_NEWSLETTER_SENDER, NewsletterSender, NewsletterSenders};
use crate::enums::NewsletterStatus;
use crate::models::{NewsletterRecipient, model_date};

/// A bilingual Markdown email written in the admin panel and sent once to every user who still
/// takes "Product news and offers". Each text exists twice, `_es` and `_en`: Spanish readers get
/// the first, everybody else the second ([`Newsletter::locale_for`]).
#[model]
pub struct Newsletter {
    pub id: Uuid,
    pub subject_es: String,
    pub subject_en: String,
    pub preheader_es: Option<String>,
    pub preheader_en: Option<String>,
    pub body_es: String,
    pub body_en: String,
    pub sender: String,
    pub status: NewsletterStatus,
    #[serde(serialize_with = "model_date::serialize")]
    pub scheduled_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub sent_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[has_many]
    pub recipients: HasMany<NewsletterRecipient>,
}

/// What an admin writes of a newsletter: both versions' texts and who it comes from.
pub struct NewsletterTexts {
    pub subject_es: String,
    pub subject_en: String,
    pub preheader_es: Option<String>,
    pub preheader_en: Option<String>,
    pub body_es: String,
    pub body_en: String,
    pub sender: String,
}

impl Newsletter {
    /// A draft that is never saved: the admin's live preview of what the editor holds.
    #[must_use]
    pub fn unsaved(texts: NewsletterTexts) -> Self {
        Self {
            id: Uuid::nil(),
            subject_es: texts.subject_es,
            subject_en: texts.subject_en,
            preheader_es: texts.preheader_es,
            preheader_en: texts.preheader_en,
            body_es: texts.body_es,
            body_en: texts.body_en,
            sender: texts.sender,
            status: NewsletterStatus::Draft,
            scheduled_at: None,
            sent_at: None,
            created_at: None,
            updated_at: None,
            recipients: HasMany::default(),
            __connection: Default::default(),
        }
    }

    /// The two languages a newsletter is written in.
    pub const LOCALES: [&'static str; 2] = ["es", "en"];

    /// The version a reader gets: Spanish for `es`, English for anything else, since English is
    /// what a non-Spanish reader is likeliest to read (`localeFor`).
    #[must_use]
    pub fn locale_for(user_locale: Option<&str>) -> &'static str {
        if user_locale == Some("es") { "es" } else { "en" }
    }

    #[must_use]
    pub fn subject_for(&self, locale: &str) -> &str {
        in_locale(locale, &self.subject_es, &self.subject_en)
    }

    /// The preheader, `None` when it is empty.
    #[must_use]
    pub fn preheader_for(&self, locale: &str) -> Option<&str> {
        in_locale(locale, &self.preheader_es, &self.preheader_en)
            .as_deref()
            .filter(|preheader| !preheader.is_empty())
    }

    #[must_use]
    pub fn body_for(&self, locale: &str) -> &str {
        in_locale(locale, &self.body_es, &self.body_en)
    }

    #[must_use]
    pub fn from_address(&self) -> Address {
        address(&NewsletterSenders::find(&self.sender))
    }

    /// The sender itself, or the identity its entry names in `reply_to` (no-reply@ replies to
    /// hi@).
    #[must_use]
    pub fn reply_to_address(&self) -> Address {
        let sender = NewsletterSenders::find(&self.sender);
        match sender.reply_to {
            Some(key) => address(&NewsletterSenders::find(key)),
            None => address(&sender),
        }
    }
}

/// The `_es` or `_en` version of a text, as [`Newsletter::locale_for`] picks it.
fn in_locale<'a, T: ?Sized>(locale: &str, spanish: &'a T, english: &'a T) -> &'a T {
    if Newsletter::locale_for(Some(locale)) == "es" {
        spanish
    } else {
        english
    }
}

fn address(sender: &NewsletterSender) -> Address {
    Address::new(sender.address.clone()).with_name(sender.name.clone())
}

/// `Database\Factories\NewsletterFactory`: a draft from hi@ in both languages.
#[factory(Newsletter)]
pub struct NewsletterFactory;

impl NewsletterFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<Newsletter> {
        create!(Newsletter {
            subject_es: "Novedades de Whisper Money",
            subject_en: "News from Whisper Money",
            preheader_es: "Lo nuevo de este mes",
            preheader_en: "What's new this month",
            body_es: "Hola {name},\n\nEste mes hemos lanzado **algo nuevo**.",
            body_en: "Hi {name},\n\nThis month we shipped **something new**.",
            sender: DEFAULT_NEWSLETTER_SENDER,
            status: NewsletterStatus::Draft,
        })
    }

    /// Waiting for `at`, a day from now unless given.
    #[must_use]
    pub fn scheduled(self, at: Option<Timestamp>) -> Self {
        self.state(move |newsletter, _| {
            newsletter
                .status(NewsletterStatus::Scheduled)
                .scheduled_at(at.unwrap_or_else(|| {
                    laravel::now()
                        .timestamp()
                        .checked_add(24.hours())
                        .expect("a day from now")
                }))
        })
    }

    #[must_use]
    pub fn sending(self) -> Self {
        self.state(|newsletter, _| newsletter.status(NewsletterStatus::Sending))
    }

    #[must_use]
    pub fn sent(self) -> Self {
        self.state(|newsletter, _| {
            newsletter
                .status(NewsletterStatus::Sent)
                .sent_at(laravel::now().timestamp())
        })
    }
}
