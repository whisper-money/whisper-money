//! A newsletter's trip from draft to sent.

use std::collections::BTreeMap;

use app::enums::{NewsletterRecipientStatus, NewsletterStatus};
use app::jobs::newsletters::{DispatchNewsletterJob, SendNewsletterJob};
use app::mail::NewsletterMail;
use app::models::{Newsletter, NewsletterRecipient};
use app::services::newsletters::{self, TestRecipient};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

use super::{draft, fresh_newsletter, marketing, reader};

async fn recipients_of(newsletter: &Newsletter) -> laravel::Result<Vec<NewsletterRecipient>> {
    NewsletterRecipient::query()
        .filter(NewsletterRecipient::newsletter_id.eq(newsletter.id))
        .get()
        .await
}

#[laravel::test]
async fn sends_a_draft_to_the_audience_in_each_reader_s_language_and_marks_it_sent(
    _app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let spanish = reader(Some("es")).await?;
    let french = reader(Some("fr")).await?;
    let opted_out = reader(None).await?;
    marketing(&opted_out, false).await?;
    let newsletter = draft().await?;

    newsletters::send_now(&newsletter).await?;

    let fresh = fresh_newsletter(newsletter.id).await?;
    assert_eq!(fresh.status, NewsletterStatus::Sent);
    assert!(fresh.sent_at.is_some());
    let recipients = recipients_of(&newsletter).await?;
    let locales: BTreeMap<Uuid, String> = recipients.iter().map(|row| (row.user_id, row.locale.clone())).collect();
    assert_eq!(
        locales,
        BTreeMap::from([(spanish.id, "es".to_owned()), (french.id, "en".to_owned())])
    );
    assert!(
        recipients
            .iter()
            .all(|row| row.status == NewsletterRecipientStatus::Sent)
    );
    fake.assert_sent_times::<NewsletterMail>(2);
    fake.assert_sent_where::<NewsletterMail>(|sent| sent.has_to(&spanish.email) && sent.mailable().locale == "es");
    fake.assert_sent_where::<NewsletterMail>(|sent| sent.has_to(&french.email) && sent.mailable().locale == "en");
    assert!(
        fake.sent::<NewsletterMail>()
            .iter()
            .all(|sent| !sent.has_to(&opted_out.email))
    );

    Ok(())
}

#[laravel::test]
async fn queues_one_job_per_recipient_on_the_emails_queue(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake().only::<SendNewsletterJob>();
    for _ in 0..3 {
        reader(None).await?;
    }
    let newsletter = draft().await?;

    newsletters::send_now(&newsletter).await?;

    let pushed = queue.pushed::<SendNewsletterJob>();
    assert_eq!(pushed.len(), 3);
    assert!(pushed.iter().all(|job| job.queue() == "emails"));
    assert_eq!(recipients_of(&newsletter).await?.len(), 3);

    Ok(())
}

#[laravel::test]
async fn never_sends_the_same_newsletter_twice(_app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    reader(None).await?;
    reader(None).await?;
    let newsletter = draft().await?;

    newsletters::send_now(&newsletter).await?;
    assert!(newsletters::send_now(&newsletter).await.is_err());

    // A fan-out retried after a crash finds the rows already there.
    let mut sent = fresh_newsletter(newsletter.id).await?;
    update!(sent {
        status: NewsletterStatus::Sending
    })
    .await?;
    newsletters::dispatch(newsletter.id).await?;

    fake.assert_sent_times::<NewsletterMail>(2);
    assert_eq!(recipients_of(&newsletter).await?.len(), 2);

    Ok(())
}

fn app_without_a_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("DB_QUEUE_TABLE", "no_such_jobs")
        .create()
}

#[laravel::test(app = app_without_a_queue)]
async fn undoes_the_claim_when_the_fan_out_cannot_be_queued(_app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;

    assert!(newsletters::send_now(&newsletter).await.is_err());

    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Draft);

    Ok(())
}

#[laravel::test]
async fn resumes_a_fan_out_stalled_in_sending_and_leaves_a_recent_one_alone(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut stalled = Newsletter::factory().sending().create().await?;
    update!(stalled {
        updated_at: Some(laravel::now().timestamp().checked_sub(2.hours())?)
    })
    .await?;
    Newsletter::factory().sending().create().await?;

    assert_eq!(newsletters::resume_stalled().await?, 1);

    let pushed = queue.pushed::<DispatchNewsletterJob>();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].job().newsletter.id, stalled.id);

    Ok(())
}

#[laravel::test]
async fn resolves_the_audience_when_it_sends_not_when_it_is_scheduled(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let newsletter = draft().await?;
    newsletters::schedule(&newsletter, laravel::now().timestamp().checked_add(1.hours())?).await?;
    let late_signup = reader(None).await?;

    app.travel_to(laravel::now().timestamp().checked_add(2.hours())?);
    app.command("newsletters:send-scheduled").await.assert_successful();

    fake.assert_sent_to::<NewsletterMail>(late_signup.email.as_str());

    Ok(())
}

#[laravel::test]
async fn schedules_a_draft_in_utc_and_unschedules_it_back_to_draft(_app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;
    let tomorrow_at_nine_in_madrid: Timestamp = laravel::now()
        .timestamp()
        .in_tz("Europe/Madrid")?
        .checked_add(1.days())?
        .with()
        .hour(9)
        .minute(0)
        .second(0)
        .subsec_nanosecond(0)
        .build()?
        .timestamp();

    newsletters::schedule(&newsletter, tomorrow_at_nine_in_madrid).await?;

    let scheduled = fresh_newsletter(newsletter.id).await?;
    assert_eq!(scheduled.status, NewsletterStatus::Scheduled);
    assert_eq!(scheduled.scheduled_at, Some(tomorrow_at_nine_in_madrid));

    newsletters::unschedule(&scheduled).await?;

    let unscheduled = fresh_newsletter(newsletter.id).await?;
    assert_eq!(unscheduled.status, NewsletterStatus::Draft);
    assert_eq!(unscheduled.scheduled_at, None);

    Ok(())
}

#[laravel::test]
async fn refuses_to_schedule_in_the_past(_app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;

    let past = laravel::now().timestamp().checked_sub(1.minutes())?;
    assert!(newsletters::schedule(&newsletter, past).await.is_err());

    Ok(())
}

async fn in_state(state: &str) -> laravel::Result<Newsletter> {
    match state {
        "scheduled" => Newsletter::factory().scheduled(None).create().await,
        "sending" => Newsletter::factory().sending().create().await,
        _ => Newsletter::factory().sent().create().await,
    }
}

#[laravel::test]
async fn only_lets_a_draft_be_scheduled_or_sent(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for state in ["scheduled", "sending", "sent"] {
        let newsletter = in_state(state).await?;

        assert!(newsletters::send_now(&newsletter).await.is_err(), "{state}");
        let tomorrow = laravel::now().timestamp().checked_add(24.hours())?;
        assert!(newsletters::schedule(&newsletter, tomorrow).await.is_err(), "{state}");
    }

    assert!(queue.pushed::<DispatchNewsletterJob>().is_empty());

    Ok(())
}

#[laravel::test]
async fn only_unschedules_a_scheduled_newsletter(_app: Application) -> laravel::Result<()> {
    for state in ["sending", "sent"] {
        let newsletter = in_state(state).await?;

        assert!(newsletters::unschedule(&newsletter).await.is_err(), "{state}");
    }

    Ok(())
}

#[laravel::test]
async fn refuses_to_unschedule_a_draft(_app: Application) -> laravel::Result<()> {
    assert!(newsletters::unschedule(&draft().await?).await.is_err());

    Ok(())
}

#[laravel::test]
async fn sends_a_test_of_both_versions_without_recipient_rows_or_marketing_checks(
    _app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let admin = create!(app::models::User::factory() { name: "Admin" }).await?;
    marketing(&admin, false).await?;
    let newsletter = draft().await?;

    newsletters::send_test(&newsletter, TestRecipient::User(Box::new(admin.clone()))).await?;
    newsletters::send_test(&newsletter, TestRecipient::Address("someone@example.com".to_owned())).await?;

    fake.assert_sent_times::<NewsletterMail>(4);
    for locale in ["es", "en"] {
        fake.assert_sent_where::<NewsletterMail>(|sent| {
            sent.has_to(&admin.email)
                && sent.mailable().locale == locale
                && sent.mailable().user.as_ref().is_some_and(|user| user.id == admin.id)
        });
        fake.assert_sent_where::<NewsletterMail>(|sent| {
            sent.has_to("someone@example.com") && sent.mailable().locale == locale && sent.mailable().user.is_none()
        });
    }
    assert_eq!(NewsletterRecipient::query().count().await?, 0);
    assert_eq!(fresh_newsletter(newsletter.id).await?.status, NewsletterStatus::Draft);

    Ok(())
}

#[laravel::test]
async fn exposes_the_audience_count_per_language(_app: Application) -> laravel::Result<()> {
    reader(Some("es")).await?;
    reader(Some("fr")).await?;

    assert_eq!(newsletters::audience_count_by_locale().await?, [("es", 1), ("en", 1)]);

    Ok(())
}
