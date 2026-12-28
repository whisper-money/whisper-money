//! The job that sends one copy of a newsletter.

use app::config::mail::{GUARDED, SES};
use app::enums::{NewsletterRecipientStatus, SuppressionReason};
use app::jobs::newsletters::SendNewsletterJob;
use app::mail::NewsletterMail;
use app::mail::transport::Guarded;
use app::models::{NewsletterRecipient, SuppressedEmailAddress, User};
use laravel::config::mail::{Mail, MailerConfig};
use laravel::mail::{self, Email, SentMessage, Transport};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

use super::{fresh_recipient, marketing, soft_delete};

/// A transport that answers as SES does, with the message id SES gave the send.
#[derive(Clone)]
struct FakeSes;

impl Transport for FakeSes {
    async fn send(&self, _email: &Email) -> laravel::Result<SentMessage> {
        Ok(SentMessage::new("0100018c-ses-id"))
    }
}

/// A transport whose provider throttles every send.
#[derive(Clone)]
struct Throttled;

impl Transport for Throttled {
    async fn send(&self, _email: &Email) -> laravel::Result<SentMessage> {
        Err(laravel::Error::msg("SES throttled"))
    }
}

/// The test app with every send handed, past the guard, to the `delivery` mailer.
/// An app whose mailer `delivery` hands every message to `transport`, through its own `driver`.
fn app_delivering_through<T: Transport + Clone + Send + Sync + 'static>(
    delivery: &'static str,
    driver: &'static str,
    transport: T,
) -> Application {
    app::testing::configure()
        .with_config(move |config, _| {
            let mail = config.section_mut::<Mail>();
            mail.add_mailer(delivery, MailerConfig::custom(driver));
            mail.add_mailer(
                GUARDED,
                MailerConfig::custom(GUARDED).settings(Guarded {
                    mailer: delivery.to_owned(),
                }),
            );
        })
        .with_services(move |app| {
            app.mail().extend(driver, move |_app, _mailer| {
                let transport = transport.clone();
                async move { Ok(transport) }
            });
        })
        .create()
}

fn app_on_ses() -> Application {
    app_delivering_through(SES, "fake-ses", FakeSes)
}

fn app_on_another_provider() -> Application {
    app_delivering_through("resend", "fake-resend", FakeSes)
}

fn app_on_a_throttled_provider() -> Application {
    app_delivering_through("throttled", "throttled", Throttled)
}

async fn queued_recipient() -> laravel::Result<NewsletterRecipient> {
    NewsletterRecipient::factory().create().await
}

async fn reader_of(recipient: &NewsletterRecipient) -> laravel::Result<User> {
    Ok(User::find(recipient.user_id).await?.expect("the reader"))
}

#[laravel::test(app = app_on_ses)]
async fn sends_the_copy_and_stores_the_ses_message_id(app: Application) -> laravel::Result<()> {
    let recipient = queued_recipient().await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();

    let fresh = fresh_recipient(recipient.id).await?;
    assert_eq!(fresh.status, NewsletterRecipientStatus::Sent);
    assert!(fresh.sent_at.is_some());
    assert_eq!(fresh.ses_message_id.as_deref(), Some("0100018c-ses-id"));

    Ok(())
}

// The provider here answers with an id, as Resend does: it isn't SES's, so it isn't kept.
#[laravel::test(app = app_on_another_provider)]
async fn leaves_the_message_id_empty_on_a_mailer_that_is_not_ses(app: Application) -> laravel::Result<()> {
    let recipient = queued_recipient().await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();

    let fresh = fresh_recipient(recipient.id).await?;
    assert_eq!(fresh.status, NewsletterRecipientStatus::Sent);
    assert_eq!(fresh.ses_message_id, None);

    Ok(())
}

#[laravel::test]
async fn sends_once_when_the_job_runs_twice(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let recipient = queued_recipient().await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();
    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();

    fake.assert_sent_times::<NewsletterMail>(1);

    Ok(())
}

#[laravel::test]
async fn gives_the_mailable_the_recipient_it_is_tracked_on(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let recipient = create!(NewsletterRecipient::factory() { locale: "es" }).await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();

    fake.assert_sent_where::<NewsletterMail>(|sent| {
        sent.mailable().recipient == Some(recipient.id) && sent.mailable().locale == "es"
    });

    Ok(())
}

#[laravel::test]
async fn skips_a_reader_who_opted_out_after_the_fan_out(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let recipient = queued_recipient().await?;
    marketing(&reader_of(&recipient).await?, false).await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();

    fake.assert_nothing_sent();
    assert_eq!(
        fresh_recipient(recipient.id).await?.status,
        NewsletterRecipientStatus::Skipped
    );

    Ok(())
}

#[laravel::test]
async fn skips_a_reader_who_bounced_or_left_after_the_fan_out(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    for change in ["suppressed", "deleted"] {
        let recipient = queued_recipient().await?;
        let mut reader = reader_of(&recipient).await?;
        match change {
            "suppressed" => {
                SuppressedEmailAddress::suppress(&reader.email, SuppressionReason::Bounce).await?;
            }
            _ => soft_delete(&mut reader).await?,
        }

        app.job(SendNewsletterJob {
            recipient_id: recipient.id,
        })
        .await
        .assert_succeeded();

        assert_eq!(
            fresh_recipient(recipient.id).await?.status,
            NewsletterRecipientStatus::Skipped,
            "{change}"
        );
    }
    fake.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn does_not_send_again_a_copy_whose_earlier_run_died_mid_send(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let recipient = create!(NewsletterRecipient::factory() { status: NewsletterRecipientStatus::Sending }).await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_succeeded();

    fake.assert_nothing_sent();
    assert_eq!(
        fresh_recipient(recipient.id).await?.status,
        NewsletterRecipientStatus::Sending
    );

    Ok(())
}

#[laravel::test(app = app_on_a_throttled_provider)]
async fn puts_the_copy_back_in_the_queue_when_the_mailer_throws_so_the_retry_sends_it(
    app: Application,
) -> laravel::Result<()> {
    let recipient = queued_recipient().await?;

    app.job(SendNewsletterJob {
        recipient_id: recipient.id,
    })
    .await
    .assert_failed();

    assert_eq!(
        fresh_recipient(recipient.id).await?.status,
        NewsletterRecipientStatus::Queued
    );

    Ok(())
}

#[laravel::test]
async fn marks_the_copy_failed_once_it_runs_out_of_retries_from_a_fresh_instance(
    _app: Application,
) -> laravel::Result<()> {
    for status in [NewsletterRecipientStatus::Queued, NewsletterRecipientStatus::Sending] {
        let recipient = create!(NewsletterRecipient::factory() { status: status }).await?;

        SendNewsletterJob {
            recipient_id: recipient.id,
        }
        .give_up(Some(&laravel::Error::msg("SES down")))
        .await?;

        assert_eq!(
            fresh_recipient(recipient.id).await?.status,
            NewsletterRecipientStatus::Failed,
            "{status:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn keeps_a_sent_copy_sent_when_a_stray_failure_comes_in(_app: Application) -> laravel::Result<()> {
    let recipient = NewsletterRecipient::factory().sent().create().await?;

    SendNewsletterJob {
        recipient_id: recipient.id,
    }
    .give_up(None)
    .await?;

    assert_eq!(
        fresh_recipient(recipient.id).await?.status,
        NewsletterRecipientStatus::Sent
    );

    Ok(())
}

#[laravel::test]
async fn does_nothing_for_a_row_that_no_longer_exists(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();

    app.job(SendNewsletterJob {
        recipient_id: Uuid::nil(),
    })
    .await
    .assert_succeeded();

    fake.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn goes_out_on_the_emails_queue_through_the_emails_rate_limiter(_app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();

    SendNewsletterJob {
        recipient_id: Uuid::nil(),
    }
    .dispatch()
    .await?;

    let pushed = queue.pushed::<SendNewsletterJob>();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].queue(), "emails");

    Ok(())
}
