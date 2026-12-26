//! The update emails against PHP's: every view of `resources/views/mail/updates` in every
//! language, as a campaign and as a notice, as `fixtures/update-mails-by-php.php` rendered them;
//! then `App\Mail\UpdateEmail` itself, ported from the update cases of
//! `tests/Feature/MarketingEmailOptOutTest.php`, `tests/Feature/MailSenderTest.php`,
//! `tests/Feature/McpLaunchEmailTest.php` and `tests/Feature/BlackFriday2026CampaignTest.php`.

use app::locale::Translations;
use app::mail::updates::{self, Reader, Standing, UpdateEmail};
use app::models::User;
use app::pricing;
use laravel::mail::{self, Email};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use super::app_like_the_fixtures;

#[laravel::test(app = app_like_the_fixtures)]
async fn update_mails_render_as_php_renders_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T12:00:00Z".parse::<Timestamp>()?);
    let fixture: Value = serde_json::from_str(include_str!("../fixtures/update-mails-by-php.json"))?;
    let name = fixture["user_name"].as_str().expect("a name");
    let unsubscribe_url = fixture["unsubscribe_url"].as_str();
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), (updates::VIEWS.len() + 2) * 3 * 2);

    for case in cases {
        let (view, locale) = (
            case["view"].as_str().expect("a view"),
            case["locale"].as_str().expect("a locale"),
        );
        let lines = Translations::of(locale);
        let standing = match case["state"].as_str() {
            Some("grace") => Standing::GracePeriod,
            Some("billed") => Standing::Billed,
            _ => Standing::Free,
        };
        let reader = Reader {
            lines: &lines,
            locale,
            name,
            standing,
        };
        let body = updates::body(view, &reader).expect("a ported view");
        let marketing = case["marketing"].as_bool() == Some(true);
        let mail = updates::with_footer(body, unsubscribe_url.filter(|_| marketing), &lines);

        // The generator's libxml (2.14 and later) writes a no-break space as is; the one CI and
        // production run, and so the Rust inliner, as `&nbsp;` (see `drip_replay.rs`).
        let php_html = case["html"].as_str().expect("html").replace('\u{a0}', "&nbsp;");
        assert_eq!(mail.html(&lines), php_html, "the HTML of {view} in {locale}");
        assert_eq!(
            mail.text(&lines),
            case["text"].as_str().expect("text"),
            "the text of {view} in {locale}"
        );
        assert_eq!(
            lines.get("40% off Whisper Money until 1 December"),
            case["subject"].as_str().expect("a subject")
        );
    }

    Ok(())
}

const MCP_LAUNCH: &str = "mcp-launch-aug-2026";

async fn render(user: User, view: &str, subject: &str, marketing: bool) -> laravel::Result<Email> {
    mail::render(UpdateEmail::new(user, view.to_owned(), subject.to_owned(), marketing).await?)
}

async fn reader(name: &str, locale: &str) -> laravel::Result<User> {
    create!(User::factory() { name: name, locale: Some(locale.to_owned()) }).await
}

fn header<'a>(email: &'a Email, name: &str) -> Option<&'a str> {
    email
        .headers()
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn html(email: &Email) -> &str {
    email.html().expect("an HTML part")
}

#[laravel::test]
async fn it_carries_the_same_link_on_an_update_campaign(_app: Application) -> laravel::Result<()> {
    let email = render(
        User::factory().create().await?,
        MCP_LAUNCH,
        "Update from Whisper Money",
        true,
    )
    .await?;

    assert!(header(&email, "List-Unsubscribe").is_some_and(|value| value.contains("unsubscribe/marketing")));
    assert_eq!(
        header(&email, "List-Unsubscribe-Post"),
        Some("List-Unsubscribe=One-Click")
    );
    assert!(html(&email).contains("Stop receiving news and offers"));

    Ok(())
}

#[laravel::test]
async fn it_offers_no_unsubscribe_on_an_operational_update(_app: Application) -> laravel::Result<()> {
    let email = render(
        User::factory().create().await?,
        MCP_LAUNCH,
        "Update from Whisper Money",
        false,
    )
    .await?;

    assert_eq!(header(&email, "List-Unsubscribe"), None);
    assert_eq!(header(&email, "List-Unsubscribe-Post"), None);
    assert!(!html(&email).contains("Stop receiving news and offers"));

    Ok(())
}

#[laravel::test]
async fn update_email_translates_its_subject_and_leaves_untranslated_ones_verbatim(
    _app: Application,
) -> laravel::Result<()> {
    let user = reader("Ana", "es").await?;

    // The subject doubles as a translation key, resolved in the reader's language.
    let translated = render(
        user.clone(),
        "first-update-jan-2026",
        "Ask ChatGPT how much you spent this month",
        true,
    )
    .await?;
    let verbatim = render(user, "first-update-jan-2026", "Update from Whisper Money", true).await?;

    assert_eq!(translated.subject(), "Pregúntale a ChatGPT cuánto has gastado este mes");
    assert_eq!(verbatim.subject(), "Update from Whisper Money");
    // Replies reach the founders: update emails invite people to write back.
    assert!(
        verbatim
            .reply_to()
            .iter()
            .any(|address| address.email() == "hi@whisper.money")
    );

    Ok(())
}

#[laravel::test]
async fn it_renders_the_launch_email_in_english(_app: Application) -> laravel::Result<()> {
    let email = render(
        reader("Ada", "en").await?,
        MCP_LAUNCH,
        "Ask ChatGPT how much you spent this month",
        true,
    )
    .await?;

    assert_eq!(email.subject(), "Ask ChatGPT how much you spent this month");
    for text in [
        "Hi Ada,",
        "I just wanted to know one number",
        "The data was never the problem.",
        "How much did I spend on restaurants this month?",
        "It comes with Pro, by the way.",
        "https://youtu.be/QSSd6z5UZ_M",
        "The video is in Spanish.",
    ] {
        assert!(
            html(&email).contains(&app::mail::markdown::escape(text)) || html(&email).contains(text),
            "{text}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn it_renders_the_launch_email_in_spanish_without_the_video_language_note(
    _app: Application,
) -> laravel::Result<()> {
    let email = render(
        reader("Ada", "es").await?,
        MCP_LAUNCH,
        "Ask ChatGPT how much you spent this month",
        true,
    )
    .await?;

    assert_eq!(email.subject(), "Pregúntale a ChatGPT cuánto has gastado este mes");
    for text in [
        "Hola Ada,",
        "Solo quería saber un número",
        "El problema nunca fueron los datos.",
        "¿Cuánto me he gastado este mes en restaurantes?",
        "Va incluido en Pro, por cierto.",
        "https://youtu.be/QSSd6z5UZ_M",
    ] {
        assert!(
            html(&email).contains(&app::mail::markdown::escape(text)) || html(&email).contains(text),
            "{text}"
        );
    }
    // The video is already in Spanish, so the heads-up only ships elsewhere.
    assert!(!html(&email).contains("The video is in Spanish."));

    Ok(())
}

const BLACK_FRIDAY_VIEWS: [(&str, &str); 2] = [
    ("black-friday-2026", "40% off Whisper Money until 1 December"),
    ("black-friday-last-day-2026", "Last day: 40% off ends tonight"),
];

#[laravel::test]
async fn it_renders_the_code_the_prices_and_the_unsubscribe_link_in_each_language(
    _app: Application,
) -> laravel::Result<()> {
    let expected = [
        (
            "en",
            [
                "€32.36 a year",
                "€5.39 a month for 12 months",
                "€53.94 a year",
                "Stop receiving news and offers",
            ],
        ),
        (
            "es",
            [
                "32,36 € al año",
                "5,39 € al mes durante 12 meses",
                "53,94 € al año",
                "Dejar de recibir novedades y ofertas",
            ],
        ),
        (
            "fr",
            [
                "32,36 € par an",
                "5,39 € par mois pendant 12 mois",
                "53,94 € par an",
                "Ne plus recevoir les nouveautés et offres",
            ],
        ),
    ];
    for (view, subject) in BLACK_FRIDAY_VIEWS {
        for (locale, texts) in expected {
            let email = render(reader("Ana", locale).await?, view, subject, true).await?;
            let html = html(&email).replace('\u{a0}', " ").replace("&nbsp;", " ");

            assert!(
                html.contains("BLACKFRIDAY40") && html.contains("Ana"),
                "{view} {locale}"
            );
            assert!(html.contains("unsubscribe/marketing"), "{view} {locale}");
            assert!(html.contains(&laravel::url::to("/subscribe")), "{view} {locale}");
            // Signed by both founders, so nothing may speak for one of them alone.
            assert!(html.contains("Álvaro &amp; Víctor"), "{view} {locale}");
            assert!(
                !html.contains("solo developer") && !html.contains("en solitario"),
                "{view} {locale}"
            );
            for text in texts {
                assert!(html.contains(text), "{view} {locale}: {text}");
            }
        }
    }

    Ok(())
}

#[laravel::test]
async fn it_sends_the_subject_in_the_readers_language(_app: Application) -> laravel::Result<()> {
    let expected = [
        (BLACK_FRIDAY_VIEWS[0], "en", "40% off Whisper Money until 1 December"),
        (
            BLACK_FRIDAY_VIEWS[0],
            "es",
            "Whisper Money con un 40% de descuento hasta el 1 de diciembre",
        ),
        (BLACK_FRIDAY_VIEWS[1], "en", "Last day: 40% off ends tonight"),
        (
            BLACK_FRIDAY_VIEWS[1],
            "es",
            "Último día: el 40% de descuento acaba esta noche",
        ),
    ];
    for ((view, subject), locale, translated) in expected {
        let email = render(reader("Ana", locale).await?, view, subject, true).await?;
        assert_eq!(email.subject(), translated);
    }

    Ok(())
}

#[test]
fn it_quotes_the_prices_checkout_charges_with_the_40_percent_the_code_takes_off() {
    let plans = pricing::plans(pricing::DEFAULT_TIER);
    let (monthly, yearly) = (
        plans["monthly"]["price"].as_f64().expect("a monthly price"),
        plans["yearly"]["price"].as_f64().expect("a yearly price"),
    );
    let rounded = |price: f64| (price * 100.0).round() / 100.0;

    assert_eq!((monthly, yearly), (8.99, 53.94));
    assert_eq!(rounded(monthly * 0.6), 5.39);
    assert_eq!(rounded(yearly * 0.6), 32.36);
    assert_eq!(rounded(yearly * 0.6 / 12.0), 2.7);
}

/// The body lines are held by `update_mails_render_as_php_renders_them`; this holds the subjects.
#[laravel::test]
async fn every_campaign_subject_is_translated(_app: Application) {
    let black_friday = BLACK_FRIDAY_VIEWS.map(|(_, subject)| subject);
    let price_increase = [
        "€3.99 becomes €8.99 on 1 October",
        "If your subscription ends, you lose the €3.99 price",
        "Your price is not going up",
        "Your last chance at €3.99 ends on Wednesday",
        "Last chance to keep your old price",
        "After 1 October, nobody else can get your price",
        "My mistake: the €3.99 price is extended to Thursday",
    ];

    for (locale, subjects) in [
        ("es", &black_friday[..]),
        ("fr", &black_friday[..]),
        ("es", &price_increase[..]),
    ] {
        for subject in subjects {
            assert_ne!(Translations::of(locale).get(subject), *subject, "in {locale}");
        }
    }
}
