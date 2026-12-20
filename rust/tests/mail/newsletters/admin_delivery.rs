//! `AdminNewsletterDeliveryTest`: the live preview, the test send, sending or scheduling, taking a
//! schedule back, and the stats of one going out.

use app::enums::NewsletterStatus;
use app::jobs::newsletters::DispatchNewsletterJob;
use app::mail::NewsletterMail;
use app::models::{Newsletter, NewsletterRecipient, User};
use laravel::db::{self, col};
use laravel::mail::{self, Email, SentMessage, Transport};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

use super::{admin, admin_app, admin_app_with, draft, form, fresh_newsletter};

/// A mailer that turns every send down.
#[derive(Clone)]
struct Refusing;

impl Transport for Refusing {
    async fn send(&self, _email: &Email) -> laravel::Result<SentMessage> {
        Err(laravel::Error::msg("SES said no"))
    }
}

fn admin_app_on_a_refusing_mailer() -> Application {
    admin_app_with(|builder| {
        builder
            .with_config(|config, _| {
                let mail = config.section_mut::<laravel::config::mail::Mail>();
                mail.add_mailer("refusing", laravel::config::mail::MailerConfig::custom("refusing"));
                mail.default = "refusing".to_owned();
            })
            .with_services(|app| {
                app.mail()
                    .extend("refusing", |_app, _mailer| async move { Ok(Refusing) });
            })
    })
}

async fn post_send(app: &Application, admin: &User, newsletter: &Newsletter, input: serde_json::Value) -> TestResponse {
    app.post(format!("/admin/newsletters/{}/send", newsletter.id))
        .acting_as(admin)
        .from(&format!("http://localhost/admin/newsletters/{}", newsletter.id))
        .form(form(&input))
        .await
}

#[laravel::test(app = admin_app)]
async fn the_preview_renders_the_unsaved_draft_in_both_languages_with_the_real_layout_and_no_live_unsubscribe_link(
    app: Application,
) -> laravel::Result<()> {
    let admin = admin().await?;
    let response = app
        .post("/admin/newsletters/preview")
        .acting_as(&admin)
        .json(json!({
            "subject_es": "Asunto",
            "body_es": "Hola {name},\n\n**Nuevo**",
            "body_en": "",
            "sender": "hi",
        }))
        .await;
    response.assert_ok();

    let previews = response.json();
    let previews = previews.as_object().expect("an object");
    assert_eq!(previews.keys().collect::<Vec<_>>(), ["es", "en"]);
    let spanish = previews["es"].as_str().expect("the Spanish version");
    // Rendered for no reader: a click in the frame must not reach the admin's own one-click
    // unsubscribe link.
    assert!(spanish.contains("Hola,"));
    assert!(!spanish.contains("unsubscribe/marketing"));
    assert!(spanish.contains(">Nuevo</strong>"));
    assert!(spanish.contains("<html"));
    assert_eq!(Newsletter::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_preview_refuses_an_unknown_sender(app: Application) -> laravel::Result<()> {
    app.post("/admin/newsletters/preview")
        .acting_as(&admin().await?)
        .json(json!({ "sender": "ceo" }))
        .header("accept", "application/json")
        .await
        .assert_unprocessable()
        .assert_json_path("errors.sender.0", "The selected sender is invalid.");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_test_send_goes_to_the_admin_in_both_languages(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    User::factory().create().await?;
    User::factory().create().await?;
    let newsletter = draft().await?;

    app.post(format!("/admin/newsletters/{}/test", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_session_has("success", "Test sent to admin@whisper.test (Spanish and English).");

    fake.assert_sent_times::<NewsletterMail>(2);
    for locale in ["es", "en"] {
        fake.assert_sent_where::<NewsletterMail>(|sent| {
            sent.has_to("admin@whisper.test") && sent.mailable().locale == locale
        });
    }
    let recipients = NewsletterRecipient::query()
        .filter(NewsletterRecipient::newsletter_id.eq(newsletter.id))
        .count()
        .await?;
    assert_eq!(recipients, 0);

    Ok(())
}

#[laravel::test(app = admin_app_on_a_refusing_mailer)]
async fn a_failing_mailer_on_a_test_send_comes_back_as_a_message(app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;

    app.post(format!("/admin/newsletters/{}/test", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_session_has("error", "Could not send the test: SES said no");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn send_now_hands_the_draft_to_the_service(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let jobs = queue::fake().only::<DispatchNewsletterJob>();
    let newsletter = draft().await?;

    post_send(
        &app,
        &admin,
        &newsletter,
        json!({ "when": "now", "confirmation": "send" }),
    )
    .await
    .assert_redirect_to(format!("/admin/newsletters/{}", newsletter.id))
    .assert_session_has("success", "Sending started.");

    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Sending);
    jobs.assert_pushed::<DispatchNewsletterJob>();

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn nothing_goes_out_without_the_confirmation_word(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let jobs = queue::fake();

    for confirmation in [json!(null), json!("yes"), json!("5")] {
        let newsletter = draft().await?;

        post_send(
            &app,
            &admin,
            &newsletter,
            json!({ "when": "now", "confirmation": confirmation }),
        )
        .await
        .assert_redirect_back_with_errors(&["confirmation"]);

        assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Draft);
    }
    jobs.assert_nothing_pushed();

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_confirmation_word_follows_the_admin_s_language(app: Application) -> laravel::Result<()> {
    let _jobs = queue::fake();
    let mut admin = admin().await?;
    update!(admin {
        locale: Some("es".to_owned())
    })
    .await?;
    let newsletter = draft().await?;

    app.post(format!("/admin/newsletters/{}/send", newsletter.id))
        .acting_as(&admin)
        .form([("when", "now"), ("confirmation", "ENVIAR")])
        .await
        .assert_session_missing("errors")
        .assert_session_has("success", "Envío iniciado.");

    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Sending);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_schedule_is_read_as_madrid_time_and_stored_in_utc(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    app.travel_to("2026-12-07T10:00:00Z".parse::<Timestamp>()?);
    let newsletter = draft().await?;

    post_send(
        &app,
        &admin,
        &newsletter,
        json!({ "when": "later", "scheduled_at": "2026-12-08T09:30", "confirmation": "SEND" }),
    )
    .await
    .assert_session_missing("errors")
    .assert_session_has("success", "Newsletter scheduled.");

    // Madrid is UTC+1 in December.
    assert_eq!(
        fresh_newsletter(newsletter.id).await?.status,
        NewsletterStatus::Scheduled
    );
    let stored: String = db::table("newsletters")
        .filter(col("id").eq(newsletter.id))
        .value(db::raw!("cast(scheduled_at as char)"))
        .await?
        .expect("a scheduled time");
    assert_eq!(stored, "2026-12-08 08:30:00");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_schedule_must_be_in_the_future_in_madrid_time(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    // 10:00 UTC is 11:00 in Madrid: 10:30 Madrid is already past.
    app.travel_to("2026-12-07T10:00:00Z".parse::<Timestamp>()?);

    // The last one isn't zero-padded, which `Y-m-d\TH:i` refuses.
    for at in [
        "2026-12-07T10:30",
        "2026-12-07T11:00",
        "2026-12-01T12:00",
        "tomorrow",
        "",
        "2026-12-8T9:30",
    ] {
        let newsletter = draft().await?;

        post_send(
            &app,
            &admin,
            &newsletter,
            json!({ "when": "later", "scheduled_at": at, "confirmation": "SEND" }),
        )
        .await
        .assert_redirect_back_with_errors(&["scheduled_at"]);

        assert_eq!(
            fresh_newsletter(newsletter.id).await?.status,
            NewsletterStatus::Draft,
            "{at}"
        );
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_time_skipped_by_the_change_to_summer_time_is_refused_not_shifted(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    app.travel_to("2027-03-01T10:00:00Z".parse::<Timestamp>()?);
    let newsletter = draft().await?;

    // Madrid goes from 02:00 straight to 03:00 on 28 March 2027.
    post_send(
        &app,
        &admin,
        &newsletter,
        json!({ "when": "later", "scheduled_at": "2027-03-28T02:30", "confirmation": "SEND" }),
    )
    .await
    .assert_session_has(
        "errors.default.scheduled_at",
        json!(["That time does not exist in Europe/Madrid: the clocks go forward then."]),
    );

    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Draft);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn sending_something_that_is_no_longer_a_draft_is_refused_with_a_message(
    app: Application,
) -> laravel::Result<()> {
    let admin = admin().await?;
    let newsletter = Newsletter::factory().sent().create().await?;

    post_send(
        &app,
        &admin,
        &newsletter,
        json!({ "when": "now", "confirmation": "SEND" }),
    )
    .await
    .assert_session_has("error", "Only a draft can be sent or scheduled.");

    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Sent);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn scheduling_one_that_is_no_longer_a_draft_is_refused_with_a_message(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let newsletter = Newsletter::factory().scheduled(None).create().await?;

    post_send(
        &app,
        &admin,
        &newsletter,
        json!({ "when": "later", "scheduled_at": "2099-01-01T10:00", "confirmation": "SEND" }),
    )
    .await
    .assert_session_has("error", "Only a draft can be sent or scheduled.");

    assert_eq!(
        fresh_newsletter(newsletter.id).await?.status,
        NewsletterStatus::Scheduled
    );

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_admin_unschedules_a_scheduled_newsletter_back_to_draft(app: Application) -> laravel::Result<()> {
    let newsletter = Newsletter::factory().scheduled(None).create().await?;

    app.post(format!("/admin/newsletters/{}/unschedule", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_session_has("success", "Back to draft.");

    let fresh = fresh_newsletter(newsletter.id).await?;
    assert_eq!(fresh.status, NewsletterStatus::Draft);
    assert_eq!(fresh.scheduled_at, None);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn unscheduling_one_that_is_already_going_out_is_refused_with_a_message(app: Application) -> laravel::Result<()> {
    let newsletter = Newsletter::factory().sending().create().await?;

    app.post(format!("/admin/newsletters/{}/unschedule", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_session_has("error", "It is no longer scheduled: it may already be going out.");

    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Sending);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn stats_add_up_per_language_and_overall(app: Application) -> laravel::Result<()> {
    let now = Some(laravel::now().timestamp());
    let newsletter = Newsletter::factory().sent().create().await?;
    let other = Newsletter::factory().sent().create().await?;
    for _ in 0..2 {
        create!(NewsletterRecipient::factory().sent() { newsletter_id: other.id, opened_at: now }).await?;
        create!(NewsletterRecipient::factory().sent() { newsletter_id: newsletter.id, locale: "es", opened_at: now })
            .await?;
    }
    create!(NewsletterRecipient::factory().sent() { newsletter_id: newsletter.id, locale: "es", unsubscribed_at: now })
        .await?;
    create!(NewsletterRecipient::factory().sent() { newsletter_id: newsletter.id, locale: "es" }).await?;
    create!(NewsletterRecipient::factory().sent() { newsletter_id: newsletter.id, opened_at: now }).await?;
    create!(NewsletterRecipient::factory().sent() { newsletter_id: newsletter.id, bounced_at: now }).await?;
    create!(NewsletterRecipient::factory().failed() { newsletter_id: newsletter.id }).await?;
    create!(NewsletterRecipient::factory().skipped() { newsletter_id: newsletter.id }).await?;
    create!(NewsletterRecipient::factory() { newsletter_id: newsletter.id }).await?;

    app.get(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_inertia()
        .equals(
            "stats.es",
            json!({
                "recipients": 4, "queued": 0, "sending": 0, "sent": 4, "skipped": 0, "failed": 0,
                "opened": 2, "open_rate": 0.5, "bounced": 0, "unsubscribed": 1,
            }),
        )
        .equals(
            "stats.en",
            json!({
                "recipients": 5, "queued": 1, "sending": 0, "sent": 2, "skipped": 1, "failed": 1,
                "opened": 1, "open_rate": 0.5, "bounced": 1, "unsubscribed": 0,
            }),
        )
        .equals("stats.total.recipients", 9)
        .equals("stats.total.sent", 6)
        .equals("stats.total.opened", 3)
        .equals("stats.total.open_rate", 0.5);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_newsletter_still_going_out_has_stats_with_no_open_rate_before_anything_is_sent(
    app: Application,
) -> laravel::Result<()> {
    let newsletter = Newsletter::factory().sending().create().await?;
    for _ in 0..2 {
        create!(NewsletterRecipient::factory() { newsletter_id: newsletter.id }).await?;
    }

    app.get(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_inertia()
        .equals("stats.total.queued", 2)
        .equals("stats.total.open_rate", serde_json::Value::Null);

    Ok(())
}
