//! The markdown mail layout against PHP's, and the checks every send passes; `user_emails_report`
//! is the owners' monthly export, and `newsletters` the product news admins write and send.

#[path = "mail/newsletters.rs"]
mod newsletters;
#[path = "mail/updates.rs"]
mod updates;
#[path = "mail/user_emails_report.rs"]
mod user_emails_report;

use app::enums::SuppressionReason;
use app::http::handlers::{email_unsubscribe, ses_feedback};
use app::locale::Translations;
use app::mail::transport::Guarded;
use app::mail::{MarketingUnsubscribe, local_trial_end, views};
use app::models::{SuppressedEmailAddress, User, UserSetting};
use laravel::http::client;
use laravel::mail::{self, Address, Message, Transport};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde::Deserialize;

use crate::support::{during_a_backup, with_a_short_request_limit};

/// A case of `fixtures/mails-by-php.json`.
#[derive(Deserialize)]
struct RenderedByPhp {
    view: String,
    locale: String,
    input: Input,
    html: String,
    text: String,
}

#[derive(Deserialize)]
struct Input {
    name: Option<String>,
    url: String,
    minutes: Option<i64>,
}

fn app_like_the_fixtures() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

/// Every view over random names (markup, quotes, markdown, non-Latin), links and languages, as
/// `mails-by-php.php` rendered them through Laravel's `Markdown`: the same bytes, both parts.
#[laravel::test(app = app_like_the_fixtures)]
async fn mails_render_as_php_renders_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T12:00:00Z".parse::<Timestamp>()?);
    let cases: Vec<RenderedByPhp> = serde_json::from_str(include_str!("fixtures/mails-by-php.json"))?;

    for case in cases {
        let lines = Translations::of(&case.locale);
        let name = case.input.name.as_deref().unwrap_or_default();
        let mail = match case.view.as_str() {
            "mail.onboarding-import-link" => views::onboarding_import_link(&lines, name, &case.input.url, 7),
            "mail.verify-email" => views::verify_email(&lines, name, &case.input.url),
            "notifications::email" => views::reset_password(&lines, &case.input.url, case.input.minutes.unwrap_or(60)),
            other => panic!("no view for {other}"),
        };

        assert_eq!(
            mail.html(&lines),
            case.html,
            "the HTML of {} in {}",
            case.view,
            case.locale
        );
        assert_eq!(
            mail.text(&lines),
            case.text,
            "the text of {} in {}",
            case.view,
            case.locale
        );
    }

    Ok(())
}

/// `SesFeedbackTest`'s "cancels a send to a suppressed address": nothing reaches the mailer.
#[laravel::test]
async fn a_send_to_a_suppressed_address_is_cancelled(_app: Application) -> laravel::Result<()> {
    SuppressedEmailAddress::suppress("gone@example.com", SuppressionReason::Bounce).await?;
    let fake = mail::fake();

    let email = mail::render(Message::new().to("gone@example.com").subject("Hi").text("Hello"))?;
    Guarded { mailer: "log".into() }.send(&email).await?;

    fake.assert_nothing_sent();

    Ok(())
}

/// `SesFeedbackTest`'s "still sends to an address that is not suppressed" and "drops only the
/// suppressed recipient when a message has several".
#[laravel::test]
async fn only_the_suppressed_recipients_are_dropped(_app: Application) -> laravel::Result<()> {
    SuppressedEmailAddress::suppress("Gone@Example.com ", SuppressionReason::Bounce).await?;
    let fake = mail::fake();

    let email = mail::render(
        Message::new()
            .to(["fine@example.com", "gone@example.com"])
            .subject("Hi")
            .text("Hello"),
    )?;
    Guarded { mailer: "log".into() }.send(&email).await?;

    fake.assert_sent_where::<Message>(|sent| {
        sent.has_to("fine@example.com") && !sent.has_to("gone@example.com") && sent.subject() == "Hi"
    });

    Ok(())
}

/// The `emails` limiter: SES rejects what goes over 10 sends a second.
#[laravel::test]
async fn an_eleventh_send_in_a_second_waits_for_the_next_one(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let fake = mail::fake();
    let email = mail::render(Message::new().to("reader@example.com").subject("Hi").text("Hello"))?;
    let mailer = Guarded { mailer: "log".into() };

    for _ in 0..10 {
        mailer.send(&email).await?;
    }
    let mut eleventh = Box::pin(mailer.send(&email));
    assert!(task::timeout(300.milliseconds(), &mut eleventh).await.is_err());
    assert_eq!(fake.sent::<Message>().len(), 10);

    app.travel(1.seconds());
    eleventh.await?;
    assert_eq!(fake.sent::<Message>().len(), 11);

    Ok(())
}

/// A recipient of `fixtures/overlong-recipient-names-by-php.json`, and whether PHP kept their name.
#[derive(Deserialize)]
struct NamedByPhp {
    name: String,
    email: String,
    kept: bool,
}

/// `OverlongRecipientNameTest`, over names of several scripts on both sides of SES's limit: every
/// recipient is still mailed, in `To`, `Cc` and `Bcc`.
#[laravel::test]
async fn recipient_names_are_dropped_as_php_drops_them(_app: Application) -> laravel::Result<()> {
    let cases: Vec<NamedByPhp> = serde_json::from_str(include_str!("fixtures/overlong-recipient-names-by-php.json"))?;
    let named: Vec<Address> = cases
        .iter()
        .map(|case| Address::new(&case.email).with_name(&case.name))
        .collect();
    let fake = mail::fake();

    let email = mail::render(
        Message::new()
            .to(named.clone())
            .cc(named.clone())
            .bcc(named)
            .subject("Hi")
            .text("Hello"),
    )?;
    Guarded { mailer: "log".into() }.send(&email).await?;

    let sent = fake.sent::<Message>();
    assert_eq!(sent.len(), 1);
    for recipients in [sent[0].to(), sent[0].cc(), sent[0].bcc()] {
        assert_eq!(recipients.len(), cases.len());
        for (recipient, case) in recipients.iter().zip(&cases) {
            assert_eq!(recipient.email(), case.email);
            assert_eq!(
                recipient.name(),
                case.kept.then_some(case.name.as_str()),
                "{}",
                case.name
            );
        }
    }

    Ok(())
}

/// `OverlongRecipientNameTest`'s "still cancels a send to a suppressed address".
#[laravel::test]
async fn a_suppressed_address_with_an_overlong_name_is_still_cancelled(_app: Application) -> laravel::Result<()> {
    SuppressedEmailAddress::suppress("gone@example.com", SuppressionReason::Bounce).await?;
    let fake = mail::fake();

    let recipient = Address::new("gone@example.com").with_name("عبد الرحمن محمد ".repeat(12));
    let email = mail::render(Message::new().to(recipient).subject("Hi").text("Hello"))?;
    Guarded { mailer: "log".into() }.send(&email).await?;

    fake.assert_nothing_sent();

    Ok(())
}

/// `SesFeedbackTest`'s "stops a user with a suppressed address receiving emails".
#[laravel::test]
async fn a_suppressed_address_stops_the_user_receiving_emails(_app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("gone@example.com"))
        .create()
        .await?;
    assert!(user.can_receive_emails().await?);

    SuppressedEmailAddress::suppress("GONE@example.com", SuppressionReason::Complaint).await?;

    assert!(!user.can_receive_emails().await?);
    assert!(SuppressedEmailAddress::is_suppressed(" gone@EXAMPLE.com").await?);

    Ok(())
}

/// `MarketingEmailOptOutTest`'s "carries a one-click unsubscribe header and a footer link": the
/// headers point at the signed link, which the footer shows too.
#[laravel::test]
async fn a_marketing_mail_carries_a_one_click_unsubscribe(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let unsubscribe = MarketingUnsubscribe::for_user(user.id, None)?;
    let lines = Translations::of("en");

    let message = unsubscribe.headers(Message::new().to(&user.email).subject("News"));
    let message = unsubscribe
        .footer(
            views::onboarding_import_link(&lines, "Ana", "https://app.test", 7),
            &lines,
        )
        .into_message(message, &lines);
    let email = mail::render(message)?;

    assert!(
        email
            .headers()
            .contains(&("List-Unsubscribe".into(), format!("<{}>", unsubscribe.url())))
    );
    assert!(
        email
            .headers()
            .contains(&("List-Unsubscribe-Post".into(), "List-Unsubscribe=One-Click".into()))
    );
    assert!(
        unsubscribe
            .url()
            .contains(&format!("/unsubscribe/marketing/{}?signature=", user.id))
    );
    assert!(
        email
            .html()
            .unwrap_or_default()
            .contains("Stop receiving news and offers")
    );
    assert!(
        email
            .text()
            .unwrap_or_default()
            .contains("Stop receiving news and offers")
    );

    let path = &unsubscribe.url()[unsubscribe.url().find("/unsubscribe").unwrap_or_default()..];
    app.post(path).await.assert_ok();

    Ok(())
}

/// `LocalisesTrialEnd`: the trial's end on the reader's calendar, UTC when the zone doesn't parse.
#[laravel::test]
async fn the_trial_end_is_on_the_readers_calendar(_app: Application) -> laravel::Result<()> {
    let ends_at: Timestamp = "2026-03-01T02:00:00Z".parse()?;
    let american = User::factory()
        .state(|user, _| user.timezone(Some("America/New_York".to_owned())))
        .create()
        .await?;
    let legacy = User::factory()
        .state(|user, _| user.timezone(Some("Mars/Olympus".to_owned())))
        .create()
        .await?;

    assert_eq!(local_trial_end(ends_at, &american).date().to_string(), "2026-02-28");
    assert_eq!(local_trial_end(ends_at, &legacy).date().to_string(), "2026-03-01");

    Ok(())
}

fn path_of(url: &str) -> &str {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    after_scheme.find('/').map_or("/", |at| &after_scheme[at..])
}

const SES_TOPIC: &str = "arn:aws:sns:eu-west-1:123456789012:whisper-ses-feedback";

fn app_with_an_ses_topic() -> Application {
    app::testing::configure()
        .with_env("AWS_SES_TOPIC_ARN", SES_TOPIC)
        .create()
}

fn app_with_an_ses_topic_and_a_short_request_limit() -> Application {
    with_a_short_request_limit(app::testing::configure().with_env("AWS_SES_TOPIC_ARN", SES_TOPIC)).create()
}

fn bounce() -> String {
    serde_json::json!({
        "Type": "Notification",
        "TopicArn": SES_TOPIC,
        "Message": serde_json::json!({
            "notificationType": "Bounce",
            "bounce": { "bounceType": "Permanent", "bouncedRecipients": [{ "emailAddress": "gone@example.com" }] },
        }).to_string(),
    })
    .to_string()
}

/// `SesFeedbackTest`'s "prints a signed webhook URL that the endpoint accepts".
#[laravel::test(app = app_with_an_ses_topic)]
async fn the_feedback_url_command_prints_a_link_the_webhook_accepts(app: Application) -> laravel::Result<()> {
    let command = app.command("ses:feedback-url").await;
    command.assert_successful();
    let url = command.output().trim().to_owned();
    assert!(url.contains("/api/ses/feedback?signature="), "{url}");

    app.post(path_of(&url))
        .header("Content-Type", "text/plain")
        .body(bounce())
        .await
        .assert_ok();

    assert!(SuppressedEmailAddress::is_suppressed("gone@example.com").await?);

    Ok(())
}

/// SNS gives a delivery up after a minute or so, less than the nightly backup locks the tables for.
#[laravel::test(app = app_with_an_ses_topic_and_a_short_request_limit)]
async fn a_bounce_that_arrives_during_the_backup_is_still_recorded(app: Application) -> laravel::Result<()> {
    let url = laravel::url::signed_route(ses_feedback::store, ())?;

    during_a_backup(
        "suppressed_email_addresses",
        app.post(path_of(&url))
            .header("Content-Type", "text/plain")
            .body(bounce()),
    )
    .await?
    .assert_ok();

    assert!(SuppressedEmailAddress::is_suppressed("gone@example.com").await?);

    Ok(())
}

/// `MarketingEmailOptOutTest`'s "takes a one-click POST without a CSRF token": a mailbox
/// provider's RFC 8058 POST carries none, and a cross-site request without one is refused elsewhere.
#[laravel::test]
async fn a_one_click_post_needs_no_csrf_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/login")
        .header("Sec-Fetch-Site", "cross-site")
        .await
        .assert_status(419);

    for url in [
        laravel::url::signed_route(email_unsubscribe::marketing, [("user", user.id.to_string())])?,
        laravel::url::signed_route(email_unsubscribe::monthly_summary, [("user", user.id.to_string())])?,
        laravel::url::signed_route(email_unsubscribe::achievements, [("user", user.id.to_string())])?,
    ] {
        app.post(path_of(&url))
            .header("Sec-Fetch-Site", "cross-site")
            .await
            .assert_ok();
    }

    Ok(())
}

/// `MarketingEmailOptOutTest`'s "turns product news off from the signed link without a login" and
/// "refuses an unsigned unsubscribe link", in Rust: the page names what was switched off, only that
/// switches off, and a tampered link or an unknown user changes nothing.
#[laravel::test]
async fn the_signed_link_switches_off_only_its_own_category(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let url = laravel::url::signed_route(email_unsubscribe::monthly_summary, [("user", user.id.to_string())])?;

    app.get(path_of(&url).replace("signature=", "signature=0"))
        .await
        .assert_status(403);
    app.get(path_of(&laravel::url::signed_route(
        email_unsubscribe::marketing,
        [("user", "0193a5b8-0000-7000-8000-00000000dead".to_owned())],
    )?))
    .await
    .assert_status(404);
    assert!(
        UserSetting::query()
            .filter(UserSetting::user_id.eq(user.id))
            .first()
            .await?
            .is_none()
    );

    app.get(path_of(&url))
        .await
        .assert_ok()
        .assert_see("Monthly summary turned off");

    let setting = UserSetting::query()
        .filter(UserSetting::user_id.eq(user.id))
        .first()
        .await?
        .expect("a setting row");
    assert!(!setting.notify_monthly_summary);
    assert!(setting.notify_marketing);

    Ok(())
}

/// `SesFeedbackTest`'s "refuses to fetch a confirmation URL that is not an AWS host", over URLs
/// that read as an SNS host to a naive parser but not to the HTTP client's.
#[laravel::test(app = app_with_an_ses_topic)]
async fn a_confirmation_url_that_only_looks_like_sns_is_not_fetched(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let url = laravel::url::signed_route(app::http::handlers::ses_feedback::store, ())?;

    for subscribe_url in [
        "https://evil.example.com\\@sns.us-east-1.amazonaws.com/",
        "https://user@sns.us-east-1.amazonaws.com/",
        "https://sns.us-east-1.amazonaws.com:8443/",
    ] {
        let confirmation = serde_json::json!({
            "Type": "SubscriptionConfirmation",
            "TopicArn": SES_TOPIC,
            "SubscribeURL": subscribe_url,
        });
        app.post(path_of(&url))
            .header("Content-Type", "text/plain")
            .body(confirmation.to_string())
            .await
            .assert_ok();
    }

    http.assert_nothing_sent();

    Ok(())
}

/// `MessageSelector::choose()` trims the form an interval picks.
#[laravel::test]
async fn a_form_picked_by_its_interval_is_trimmed_as_laravel_does(_app: Application) -> laravel::Result<()> {
    let lines = Translations::of("en");
    let line = "{1} 1 new transaction|[2,*] :count new transactions";

    assert_eq!(lines.choice(line, 1, &[]), "1 new transaction");
    assert_eq!(lines.choice(line, 12, &[]), "12 new transactions");

    Ok(())
}
