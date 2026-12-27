//! `NewsletterTrackingTest`: the open pixel, and the unsubscribe a copy's link records.

use app::http::handlers::newsletter_opens;
use app::mail::drip::WelcomeEmail;
use app::mail::updates::UpdateEmail;
use app::mail::{MarketingUnsubscribe, NewsletterMail};
use app::models::{Newsletter, NewsletterRecipient, User};
use app::services::newsletters::{self, TestRecipient};
use base64::Engine;
use laravel::mail::{self, Email};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use regex::Regex;

use super::{fresh_recipient, tracked_recipient};

const TRANSPARENT_GIF: &str = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

fn path_of(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |at| at + 3);
    url[after_scheme..]
        .find('/')
        .map_or("/", |at| &url[after_scheme + at..])
}

fn open_pixel_url(recipient: &NewsletterRecipient) -> laravel::Result<String> {
    laravel::url::signed_route(newsletter_opens::show, recipient.id.to_string())
}

fn assert_is_pixel(response: &TestResponse) {
    response
        .assert_ok()
        .assert_header("content-type", "image/gif")
        .assert_header_missing("set-cookie")
        .assert_header_contains("cache-control", "no-store");
    let gif = base64::engine::general_purpose::STANDARD
        .decode(TRANSPARENT_GIF)
        .unwrap();
    assert_eq!(response.bytes(), gif.as_slice());
}

async fn reader_of(recipient: &NewsletterRecipient) -> laravel::Result<User> {
    let mut user = User::find(recipient.user_id).await?.expect("the reader");
    user.load(User::setting).await?;

    Ok(user)
}

async fn newsletter_of(recipient: &NewsletterRecipient) -> laravel::Result<Newsletter> {
    Ok(Newsletter::find(recipient.newsletter_id)
        .await?
        .expect("the newsletter"))
}

fn unsubscribe_url(recipient: &NewsletterRecipient) -> laravel::Result<String> {
    Ok(MarketingUnsubscribe::for_user(recipient.user_id, Some(recipient.id))?
        .url()
        .to_owned())
}

fn header<'a>(email: &'a Email, name: &str) -> Option<&'a str> {
    email
        .headers()
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[laravel::test]
async fn records_the_first_open_and_counts_every_one_after_it(app: Application) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let first_open: Timestamp = "2026-12-07T10:00:00Z".parse()?;

    app.travel_to(first_open);
    assert_is_pixel(&app.get(path_of(&open_pixel_url(&recipient)?)).await);
    app.travel_to(first_open.checked_add(1.hours())?);
    assert_is_pixel(&app.get(path_of(&open_pixel_url(&recipient)?)).await);

    let fresh = fresh_recipient(recipient.id).await?;
    assert_eq!(fresh.open_count, 2);
    assert_eq!(fresh.opened_at, Some(first_open));

    Ok(())
}

#[laravel::test]
async fn serves_the_pixel_but_records_nothing_for_a_tampered_unsigned_or_unknown_link(
    app: Application,
) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let other = tracked_recipient().await?;
    let signed = open_pixel_url(&recipient)?;
    let tampered = signed.replace(&recipient.id.to_string(), &other.id.to_string());
    let unknown = laravel::url::signed_route(
        newsletter_opens::show,
        "00000000-0000-0000-0000-000000000000".to_owned(),
    )?;

    for url in [
        tampered,
        format!("/newsletters/open/{}", recipient.id),
        format!("{signed}x"),
        unknown,
        "/newsletters/open/not-a-uuid".to_owned(),
    ] {
        assert_is_pixel(&app.get(path_of(&url)).await);
    }

    for row in [recipient, other] {
        let fresh = fresh_recipient(row.id).await?;
        assert_eq!(fresh.open_count, 0);
        assert_eq!(fresh.opened_at, None);
    }

    Ok(())
}

#[laravel::test]
async fn puts_a_signed_pixel_for_the_recipient_at_the_bottom_of_a_tracked_copy(
    _app: Application,
) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let mail = NewsletterMail::new(
        newsletter_of(&recipient).await?,
        "en",
        Some(reader_of(&recipient).await?),
        Some(recipient.id),
    );

    let html = mail::render(mail)?.html().unwrap_or_default().to_owned();

    let escaped = open_pixel_url(&recipient)?.replace('&', "&amp;");
    assert!(html.contains(&format!("src=\"{escaped}\"")), "{html}");
    assert!(
        Regex::new(r#"<img src="[^"]*newsletters/open/[^"]*" width="1" height="1" alt="""#)
            .unwrap()
            .is_match(&html)
    );
    assert!(html.find("newsletters/open").unwrap() < html.find("Stop receiving news and offers").unwrap());

    Ok(())
}

#[laravel::test]
async fn leaves_the_pixel_out_of_test_sends_and_previews(_app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let newsletter = super::draft().await?;
    let admin = super::reader(None).await?;

    newsletters::send_test(&newsletter, TestRecipient::User(Box::new(admin.clone()))).await?;
    newsletters::send_test(&newsletter, TestRecipient::Address("someone@example.com".to_owned())).await?;

    let sent = fake.sent::<NewsletterMail>();
    assert_eq!(sent.len(), 4);
    for email in &sent {
        assert!(!email.html().unwrap_or_default().contains("newsletters/open"));
        assert!(
            !header(email, "List-Unsubscribe")
                .unwrap_or_default()
                .contains("recipient=")
        );
    }
    assert!(!newsletters::render_html(&newsletter, "en", Some(admin))?.contains("newsletters/open"));

    Ok(())
}

#[laravel::test]
async fn names_the_recipient_in_a_tracked_copy_s_unsubscribe_link_and_header(_app: Application) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let mail = NewsletterMail::new(
        newsletter_of(&recipient).await?,
        "en",
        Some(reader_of(&recipient).await?),
        Some(recipient.id),
    );
    let expected = unsubscribe_url(&recipient)?;

    let email = mail::render(mail)?;

    assert_eq!(
        header(&email, "List-Unsubscribe"),
        Some(format!("<{expected}>").as_str())
    );
    assert!(
        email
            .html()
            .unwrap_or_default()
            .contains(&expected.replace('&', "&amp;"))
    );

    Ok(())
}

#[laravel::test]
async fn records_the_newsletter_unsubscribe_from_the_footer_link(app: Application) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;

    app.get(path_of(&unsubscribe_url(&recipient)?))
        .await
        .assert_ok()
        .assert_see_html("Product news and offers turned off");

    assert!(fresh_recipient(recipient.id).await?.unsubscribed_at.is_some());
    assert!(!reader_of(&recipient).await?.wants_marketing_emails());

    Ok(())
}

#[laravel::test]
async fn records_the_newsletter_unsubscribe_from_a_one_click_post_keeping_the_first_time(
    app: Application,
) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let url = unsubscribe_url(&recipient)?;
    let first: Timestamp = "2026-12-07T10:00:00Z".parse()?;

    app.travel_to(first);
    let response = app.post(path_of(&url)).await;
    response.assert_ok();
    assert_eq!(response.text(), "");
    app.travel_to(first.checked_add(24.hours())?);
    app.post(path_of(&url)).await.assert_ok();

    assert_eq!(fresh_recipient(recipient.id).await?.unsubscribed_at, Some(first));
    assert!(!reader_of(&recipient).await?.wants_marketing_emails());

    Ok(())
}

#[laravel::test]
async fn refuses_a_link_whose_recipient_was_edited(app: Application) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let other = create!(NewsletterRecipient::factory().sent() { user_id: recipient.user_id }).await?;
    let url = unsubscribe_url(&recipient)?;

    app.get(path_of(&url.replace(&recipient.id.to_string(), &other.id.to_string())))
        .await
        .assert_forbidden();

    assert_eq!(fresh_recipient(other.id).await?.unsubscribed_at, None);
    assert!(reader_of(&recipient).await?.wants_marketing_emails());

    Ok(())
}

#[laravel::test]
async fn records_nothing_for_a_recipient_row_that_belongs_to_someone_else(app: Application) -> laravel::Result<()> {
    let user = super::reader(None).await?;
    let someone_elses = tracked_recipient().await?;
    let url = MarketingUnsubscribe::for_user(user.id, Some(someone_elses.id))?
        .url()
        .to_owned();

    app.get(path_of(&url)).await.assert_ok();

    assert_eq!(fresh_recipient(someone_elses.id).await?.unsubscribed_at, None);
    let mut fresh = User::find(user.id).await?.expect("the reader");
    fresh.load(User::setting).await?;
    assert!(!fresh.wants_marketing_emails());

    Ok(())
}

#[laravel::test]
async fn keeps_old_newsletter_links_without_a_recipient_working(app: Application) -> laravel::Result<()> {
    let recipient = tracked_recipient().await?;
    let url = MarketingUnsubscribe::for_user(recipient.user_id, None)?
        .url()
        .to_owned();

    app.get(path_of(&url)).await.assert_ok();

    assert!(!reader_of(&recipient).await?.wants_marketing_emails());
    assert_eq!(fresh_recipient(recipient.id).await?.unsubscribed_at, None);

    Ok(())
}

/// `UpdateEmail` isn't ported yet: only the welcome email's link is checked.
#[laravel::test]
async fn keeps_the_unsubscribe_link_of_every_other_marketing_email_unchanged(_app: Application) -> laravel::Result<()> {
    let user = super::reader(None).await?;
    let expected = format!("<{}>", MarketingUnsubscribe::for_user(user.id, None)?.url());

    let welcome = mail::render(WelcomeEmail::new(user.clone())?)?;
    let update = mail::render(
        UpdateEmail::new(
            user,
            "mcp-launch-aug-2026".to_owned(),
            "Update from Whisper Money".to_owned(),
            true,
        )
        .await?,
    )?;

    assert_eq!(header(&welcome, "List-Unsubscribe"), Some(expected.as_str()));
    assert_eq!(header(&update, "List-Unsubscribe"), Some(expected.as_str()));

    Ok(())
}
