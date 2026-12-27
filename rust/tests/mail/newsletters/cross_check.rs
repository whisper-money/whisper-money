//! Every copy of `fixtures/newsletters-by-php.json` sent again here: the same sender, reply-to,
//! subject, unsubscribe headers and both parts, byte for byte. The signatures are left out: they
//! hang on each app's key, and the signed links have tests of their own.

use std::sync::LazyLock;

use app::mail::NewsletterMail;
use app::models::{Newsletter, User};
use laravel::mail::{self, Address, Email};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::support::first_difference;

#[derive(Deserialize)]
struct Case {
    newsletter: Fields,
    locale: String,
    user: Option<Reader>,
    recipient: Option<Uuid>,
    from: String,
    reply_to: Vec<String>,
    subject: String,
    list_unsubscribe: Option<String>,
    list_unsubscribe_post: Option<String>,
    html: String,
    text: String,
}

#[derive(Deserialize)]
struct Fields {
    subject_es: String,
    subject_en: String,
    preheader_es: Option<String>,
    preheader_en: Option<String>,
    body_es: String,
    body_en: String,
    sender: String,
}

#[derive(Deserialize)]
struct Reader {
    id: Uuid,
    name: String,
}

fn app_like_the_fixture() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn unsigned(text: &str) -> String {
    static SIGNATURE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("signature=[0-9a-f]{64}").expect("a valid pattern"));

    SIGNATURE.replace_all(text, "signature=…").into_owned()
}

/// Symfony's `Address::toString()`: the name always quoted.
fn address(address: &Address) -> String {
    match address.name() {
        Some(name) if !name.is_empty() => format!("\"{}\" <{}>", name.replace('"', "\\\""), address.email()),
        _ => address.email().to_owned(),
    }
}

fn header(email: &Email, name: &str) -> Option<String> {
    email
        .headers()
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| unsigned(value))
}

fn sent(email: &Email) -> Value {
    json!({
        "from": address(email.from()),
        "reply_to": email.reply_to().iter().map(address).collect::<Vec<_>>(),
        "subject": email.subject(),
        "list_unsubscribe": header(email, "List-Unsubscribe"),
        "list_unsubscribe_post": header(email, "List-Unsubscribe-Post"),
        "html": unsigned(email.html().unwrap_or_default()),
        "text": unsigned(email.text().unwrap_or_default()),
    })
}

fn expected(case: &Case) -> Value {
    json!({
        "from": case.from,
        "reply_to": case.reply_to,
        "subject": case.subject,
        "list_unsubscribe": case.list_unsubscribe.as_deref().map(unsigned),
        "list_unsubscribe_post": case.list_unsubscribe_post,
        // The generator's libxml writes a no-break space as is; CI's and production's, and so the
        // Rust inliner, as `&nbsp;` (see `banking_mails.rs`).
        "html": unsigned(&case.html.replace('\u{a0}', "&nbsp;")),
        "text": unsigned(&case.text),
    })
}

#[laravel::test(app = app_like_the_fixture)]
async fn copies_go_out_as_php_sends_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-20T12:00:00Z".parse::<Timestamp>()?);
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../fixtures/newsletters-by-php.json"))?;

    let mut mismatches = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let fields = &case.newsletter;
        let newsletter = create!(Newsletter::factory() {
            subject_es: fields.subject_es.clone(),
            subject_en: fields.subject_en.clone(),
            preheader_es: fields.preheader_es.clone(),
            preheader_en: fields.preheader_en.clone(),
            body_es: fields.body_es.clone(),
            body_en: fields.body_en.clone(),
            sender: fields.sender.clone(),
        })
        .await?;
        let user = match &case.user {
            Some(reader) => Some(
                create!(User::factory() {
                    id: reader.id,
                    name: reader.name.clone(),
                    email: format!("reader{}@example.com", index + 1),
                })
                .await?,
            ),
            None => None,
        };

        let email = mail::render(NewsletterMail::new(newsletter, &case.locale, user, case.recipient))?;

        if let Some(difference) = first_difference(&format!("case {index}"), &sent(&email), &expected(case)) {
            mismatches.push(difference);
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} copies differ:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.iter().take(5).cloned().collect::<Vec<_>>().join("\n\n")
    );

    Ok(())
}
