//! The forecast alert email against PHP's: the subject, the HTML and the text part, over every
//! language, the three forms of the distance and both sentences, as
//! `fixtures/forecast-alert-mails-by-php.php` rendered them.

use app::mail::ForecastAlertEmail;
use laravel::mail;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::Deserialize;

/// A case of `fixtures/forecast-alert-mails-by-php.json`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenderedByPhp {
    locale: String,
    month: String,
    months_away: i64,
    below_minimum: bool,
    subject: String,
    html: String,
    text: String,
}

fn app_like_the_fixtures() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

#[laravel::test(app = app_like_the_fixtures)]
async fn forecast_alert_emails_render_as_php_renders_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T12:00:00Z".parse::<Timestamp>()?);
    let cases: Vec<RenderedByPhp> = serde_json::from_str(include_str!("fixtures/forecast-alert-mails-by-php.json"))?;
    assert!(cases.len() >= 18);

    for case in cases {
        let email = mail::render(ForecastAlertEmail {
            locale: case.locale.clone(),
            month: case.month.clone(),
            months_away: case.months_away,
            below_minimum: case.below_minimum,
            alert_ids: Vec::new(),
        })?;
        let label = format!(
            "{} {} {} {}",
            case.locale, case.month, case.months_away, case.below_minimum
        );

        assert_eq!(email.subject(), case.subject, "the subject of {label}");
        assert_same(
            email.html().expect("an html part"),
            &case.html,
            &format!("the HTML of {label}"),
        );
        assert_same(
            email.text().expect("a text part"),
            &case.text,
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
        "{what} differs at byte {at}:\n rust: {:?}\n php:  {:?}",
        around(actual),
        around(expected)
    );
}
