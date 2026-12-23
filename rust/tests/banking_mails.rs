//! The mails about bank connections and logos against PHP's:
//! the subject, the HTML and the text part of each, in every language, as
//! `fixtures/banking-mails-by-php.php` rendered them.

use app::mail::banking::{
    BankTransactionsSyncedEmail, BankingConnectionActionRequiredEmail, BrokenBankLogosReportEmail, ClearedLogo,
    EnableBankingConnectionsCancelledEmail,
};
use app::models::{BankingConnection, User};
use laravel::mail::{self, Mailable};
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

fn app_like_the_fixtures() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn rendered(mail: impl Mailable) -> laravel::Result<(String, String, String)> {
    let email = mail::render(mail)?;
    Ok((
        email.subject().to_owned(),
        email.html().expect("an HTML part").to_owned(),
        email.text().expect("a text part").to_owned(),
    ))
}

#[laravel::test(app = app_like_the_fixtures)]
async fn banking_mails_render_as_php_renders_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T12:00:00Z".parse::<Timestamp>()?);
    let fixture: Value = serde_json::from_str(include_str!("fixtures/banking-mails-by-php.json"))?;
    let mut user = User::factory().create().await?;
    let connection = BankingConnection::factory().create().await?;
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 38);

    for case in cases {
        let locale = case["locale"].as_str().expect("a locale");
        update!(user {
            name: fixture["user_name"].as_str().expect("a name"),
            locale: Some(locale.to_owned())
        })
        .await?;
        let (subject, html, text) = match case["mail"].as_str() {
            Some("action_required") => {
                let banking_connection = BankingConnection {
                    id: case["connection"].as_str().expect("an id").parse()?,
                    aspsp_name: "Banco & Uno".to_owned(),
                    provider: serde_json::from_value(case["provider"].clone())?,
                    ..connection.clone()
                };
                rendered(BankingConnectionActionRequiredEmail {
                    user: user.clone(),
                    banking_connection,
                    reason: serde_json::from_value(case["reason"].clone())?,
                })?
            }
            Some("cancelled") => rendered(EnableBankingConnectionsCancelledEmail {
                user: user.clone(),
                removed_connections_count: case["count"].as_i64().expect("a count"),
            })?,
            Some("broken_logos") => {
                let text = |value: &Value| value.as_str().expect("text").to_owned();
                rendered(BrokenBankLogosReportEmail {
                    updated_banks: case["banks"]
                        .as_array()
                        .expect("banks")
                        .iter()
                        .map(|bank| ClearedLogo {
                            id: text(&bank["id"]).parse().expect("an id"),
                            name: text(&bank["name"]),
                            previous_logo: text(&bank["previous_logo"]),
                        })
                        .collect(),
                })?
            }
            _ => {
                let per_bank = case["per_bank"].as_object().expect("banks").clone();
                rendered(BankTransactionsSyncedEmail {
                    user: user.clone(),
                    total_transactions: per_bank.values().filter_map(Value::as_i64).sum(),
                    transactions_per_bank: per_bank,
                })?
            }
        };
        let label = format!("{} in {locale}", case["mail"]);

        assert_eq!(
            subject,
            case["subject"].as_str().expect("a subject"),
            "the subject of {label}"
        );
        // The generator's libxml (2.14 and later) writes a no-break space as is; the one CI and
        // production run, and so the Rust inliner, as `&nbsp;` (see `drip_parity.rs`).
        let php_html = case["html"].as_str().expect("HTML").replace('\u{a0}', "&nbsp;");
        assert_same(&html, &php_html, &format!("the HTML of {label}"));
        assert_same(
            &text,
            case["text"].as_str().expect("text"),
            &format!("the text of {label}"),
        );
    }

    Ok(())
}

/// Equal, or says where the two first differ.
fn assert_same(actual: &str, expected: &str, what: &str) {
    let at = actual
        .bytes()
        .zip(expected.bytes())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| actual.len().min(expected.len()));
    let around = |text: &str| {
        text.get(at.saturating_sub(120)..(at + 120).min(text.len()))
            .unwrap_or_default()
            .to_owned()
    };

    assert!(
        actual == expected,
        "{what} differs at byte {at}:\nrust: {:?}\nphp:  {:?}",
        around(actual),
        around(expected)
    );
}
