//! `NewsletterMailTest`.

use app::config::mail::NewsletterSenders;
use app::locale::Translations;
use app::mail::NewsletterMail;
use app::models::{Newsletter, User};
use laravel::mail::{self, Email};
use laravel::model::create;
use laravel::testing::prelude::*;
use regex::Regex;

fn render(mail: NewsletterMail) -> laravel::Result<Email> {
    mail::render(mail)
}

/// `NewsletterService::renderHtml()`: the HTML part `user` would get, as the admin's preview shows it.
fn render_html(newsletter: &Newsletter, locale: &str, user: Option<User>) -> laravel::Result<String> {
    Ok(render(NewsletterMail::new(newsletter.clone(), locale, user, None))?
        .html()
        .unwrap_or_default()
        .to_owned())
}

fn header<'a>(email: &'a Email, name: &str) -> Option<&'a str> {
    email
        .headers()
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[test]
fn maps_only_spanish_readers_to_the_spanish_version() {
    for (user_locale, expected) in [
        (Some("es"), "es"),
        (Some("en"), "en"),
        (Some("fr"), "en"),
        (None, "en"),
        (Some("de"), "en"),
    ] {
        assert_eq!(Newsletter::locale_for(user_locale), expected, "{user_locale:?}");
    }
}

#[laravel::test]
async fn renders_the_markdown_body_inside_the_mail_layout_with_the_hidden_preheader_first(
    _app: Application,
) -> laravel::Result<()> {
    let newsletter = create!(Newsletter::factory() {
        preheader_en: "A peek inside",
        body_en: "# Big news\n\nHi {name}, we shipped **budgets**.\n\n![Budgets](https://whisper.money/budgets.png)",
    })
    .await?;
    let ana = create!(User::factory() { name: "Ana" }).await?;

    let html = render_html(&newsletter, "en", Some(ana))?;

    assert!(html.contains("<h1"));
    assert!(html.contains("Big news"));
    assert!(
        Regex::new(r"Hi Ana, we shipped <strong[^>]*>budgets</strong>\.")
            .unwrap()
            .is_match(&html)
    );
    assert!(html.contains("src=\"https://whisper.money/budgets.png\""));
    assert!(html.contains("Stop receiving news and offers"));
    assert!(html.find("A peek inside").unwrap() < html.find("whisper_money_e.png").unwrap());

    Ok(())
}

#[laravel::test]
async fn renders_the_spanish_version_in_spanish_layout_strings_included(_app: Application) -> laravel::Result<()> {
    let newsletter = create!(Newsletter::factory() { body_es: "Hola {name}, cuerpo en español." }).await?;
    let ana = create!(User::factory() { name: "Ana" }).await?;

    let html = render_html(&newsletter, "es", Some(ana))?;

    assert!(html.contains("Hola Ana, cuerpo en español."));
    assert!(html.contains(&Translations::of("es").get("All rights reserved.")));
    assert!(!html.contains("All rights reserved."));

    Ok(())
}

#[laravel::test]
async fn escapes_a_name_that_tries_to_inject_markdown_or_html(_app: Application) -> laravel::Result<()> {
    let newsletter = create!(Newsletter::factory() { body_en: "Hi {name}!" }).await?;
    let user = create!(User::factory() { name: "<script>x</script> *[click](https://evil.test)*" }).await?;

    let html = render_html(&newsletter, "en", Some(user))?;

    assert!(!html.contains("<script>x"));
    assert!(!html.contains("href=\"https://evil.test\""));
    assert!(!html.contains("<em>"));
    assert!(
        html.contains("&lt;script&gt;x&lt;/script&gt; *[click](https://evil.test)*"),
        "{html}"
    );

    Ok(())
}

#[laravel::test]
async fn drops_the_placeholder_naturally_when_the_reader_has_no_name(_app: Application) -> laravel::Result<()> {
    let nameless = create!(User::factory() { name: "  " }).await?;
    for (body, expected) in [
        ("Hi {name}, welcome back.", "Hi, welcome back."),
        ("Thanks, {name}.", "Thanks."),
        ("{name}, look at this.", "look at this."),
        ("Thanks, **{name}**.", "Thanks."),
    ] {
        let newsletter = create!(Newsletter::factory() { body_en: body, subject_en: "News for you, {name}" }).await?;

        let email = render(NewsletterMail::new(newsletter, "en", Some(nameless.clone()), None))?;

        assert!(email.html().unwrap_or_default().contains(expected), "{body}");
        assert_eq!(email.subject(), "News for you");
    }

    Ok(())
}

#[laravel::test]
async fn puts_the_name_in_the_subject_and_preheader_as_plain_text(_app: Application) -> laravel::Result<()> {
    let newsletter =
        create!(Newsletter::factory() { subject_en: "For you, {name}", preheader_en: "Psst {name}" }).await?;
    let user = create!(User::factory() { name: "Tom & <Jerry>" }).await?;

    let email = render(NewsletterMail::new(newsletter, "en", Some(user), None))?;

    assert_eq!(email.subject(), "For you, Tom & <Jerry>");
    assert!(
        email
            .html()
            .unwrap_or_default()
            .contains("Psst Tom &amp; &lt;Jerry&gt;")
    );

    Ok(())
}

#[laravel::test]
async fn sends_from_the_chosen_sender_and_replies_to_it(_app: Application) -> laravel::Result<()> {
    for (sender, from, reply_to) in [
        ("hi", "hi@whisper.money", "hi@whisper.money"),
        ("victor", "victor@whisper.money", "victor@whisper.money"),
        ("alvaro", "alvaro@whisper.money", "alvaro@whisper.money"),
        ("no_reply", "no-reply@whisper.money", "hi@whisper.money"),
    ] {
        let newsletter = create!(Newsletter::factory() { sender: sender }).await?;

        let email = render(NewsletterMail::new(newsletter, "en", None, None))?;

        assert_eq!(email.from().email(), from, "{sender}");
        assert_eq!(
            email
                .reply_to()
                .iter()
                .map(|address| address.email())
                .collect::<Vec<_>>(),
            [reply_to]
        );
    }

    Ok(())
}

#[laravel::test]
async fn lists_the_configured_senders(_app: Application) -> laravel::Result<()> {
    assert_eq!(NewsletterSenders::keys(), ["hi", "no_reply", "victor", "alvaro"]);

    Ok(())
}

#[laravel::test]
async fn carries_the_one_click_unsubscribe_headers_for_a_real_reader_only(_app: Application) -> laravel::Result<()> {
    let newsletter = super::draft().await?;
    let user = super::reader(None).await?;

    let with_user = render(NewsletterMail::new(newsletter.clone(), "en", Some(user), None))?;
    let preview = render(NewsletterMail::new(newsletter, "en", None, None))?;

    assert!(header(&with_user, "List-Unsubscribe").is_some());
    assert!(header(&with_user, "List-Unsubscribe-Post").is_some());
    assert!(header(&preview, "List-Unsubscribe").is_none());
    assert!(header(&preview, "List-Unsubscribe-Post").is_none());

    Ok(())
}
