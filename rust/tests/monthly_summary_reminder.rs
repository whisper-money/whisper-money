//! The nudge for a month that isn't ready to report (`MonthlySummaryReminderEmailTest.php`), and
//! the cooldown it shares with the other nudges (`NudgeCooldownTest.php`).

use crate::support::with_a_refusing_mailer;
use app::enums::DripEmailType;
use app::http::handlers::email_unsubscribe;
use app::jobs::drip::SendMonthlySummaryReminderEmailJob;
use app::mail::drip::MonthlySummaryReminderEmail;
use app::mail::markdown::escape;
use app::models::{User, UserMailLog};
use laravel::db;
use laravel::mail::{self, QueuedEmail};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::date;

async fn reminder_for(user: &User) -> laravel::Result<QueuedEmail<MonthlySummaryReminderEmail>> {
    let fake = mail::fake();
    mail::to("reader@example.com")
        .queue(MonthlySummaryReminderEmail::new(
            user.clone(),
            date(2026, 11, 1),
            date(2026, 12, 10),
        )?)
        .await?;

    Ok(fake.queued::<MonthlySummaryReminderEmail>().remove(0))
}

/// The deadline prints as a Carbon string: PHP's public `$deadline` overrides the formatted one in
/// the view, a bug the PHP test pins down and this keeps.
#[laravel::test]
async fn it_names_the_month_and_the_deadline_the_summary_goes_out_on_anyway(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { name: "Ana" }).await?;

    let mail = reminder_for(&user).await?;
    let html = mail.html().expect("an HTML part");

    assert_eq!(mail.subject(), "Your November summary is waiting on your data");
    assert_eq!(mail.from().email(), "hi@whisper.money");
    assert_eq!(mail.from().name(), Some("Álvaro and Víctor"));
    for line in [
        "Your November summary is waiting on you",
        "Hi Ana,",
        "It goes out on 2026-12-10 00:00:00 whatever happens.",
        "Update my data",
        "http://localhost/dashboard",
        "And if you are done with November and there is nothing left to add, ignore this: the summary will arrive on its own.",
        "Turn the monthly summary off",
    ] {
        assert!(html.contains(line), "{line}");
    }

    Ok(())
}

#[laravel::test]
async fn it_carries_a_signed_one_click_unsubscribe_link_in_the_body_and_the_headers(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let unsubscribe = laravel::url::signed_route(email_unsubscribe::monthly_summary, [("user", user.id.to_string())])?;

    let mail = reminder_for(&user).await?;

    assert!(mail.html().expect("an HTML part").contains(&escape(&unsubscribe)));
    let headers: Vec<(String, String)> = mail
        .headers()
        .iter()
        .filter(|(name, _)| name.starts_with("List-Unsubscribe"))
        .cloned()
        .collect();
    assert_eq!(
        headers,
        [
            ("List-Unsubscribe".to_owned(), format!("<{unsubscribe}>")),
            (
                "List-Unsubscribe-Post".to_owned(),
                "List-Unsubscribe=One-Click".to_owned()
            ),
        ]
    );

    Ok(())
}

/// PHP's test switches the app's locale; here the reader's own is what the queued mail renders in.
#[laravel::test]
async fn it_is_translated_the_month_name_included(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { locale: Some("es".to_owned()) }).await?;

    let mail = reminder_for(&user).await?;
    let html = mail.html().expect("an HTML part");

    assert_eq!(mail.subject(), "Tu resumen de noviembre espera tus datos");
    assert!(html.contains("Desactivar el resumen mensual"));
    assert!(html.contains("Sale el 2026-12-10 00:00:00 pase lo que pase."));

    Ok(())
}

async fn nudge_sent_days_ago(user: &User, email_type: DripEmailType, days: i64) -> laravel::Result<()> {
    create!(UserMailLog {
        user_id: user.id,
        email_type,
        email_identifier: format!("seed-{}", email_type.as_str()),
        sent_at: laravel::now().timestamp() - (days * 24).hours(),
    })
    .await?;

    Ok(())
}

async fn remind(app: &Application, user: &User) {
    app.job(SendMonthlySummaryReminderEmailJob {
        user: user.clone(),
        period: "2026-11".to_owned(),
        deadline: "2026-12-10".to_owned(),
    })
    .await
    .assert_succeeded();
}

#[laravel::test]
async fn a_nudge_is_held_back_when_another_landed_in_the_last_few_days(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    nudge_sent_days_ago(&user, DripEmailType::InactiveNoBank, 2).await?;

    remind(&app, &user).await;

    fake.assert_queued_times::<MonthlySummaryReminderEmail>(0);

    Ok(())
}

#[laravel::test]
async fn it_goes_through_once_the_cooldown_has_passed(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    nudge_sent_days_ago(&user, DripEmailType::InactiveNoBank, 6).await?;

    remind(&app, &user).await;

    fake.assert_queued::<MonthlySummaryReminderEmail>();
    // Logged under its month, so the next pass of the window doesn't send it again.
    remind(&app, &user).await;
    fake.assert_queued_times::<MonthlySummaryReminderEmail>(1);

    Ok(())
}

fn queueing_on_a_refusing_mailer() -> Application {
    with_a_refusing_mailer(app::testing::configure().with_env("QUEUE_CONNECTION", "database")).create()
}

/// Rust's delivery job tries three times (after 10 seconds and a minute more) where PHP's mailable
/// says five (after 2, 5, 10 and 30 seconds). The `emails` rate limit is the mailer's, and costs
/// no try.
#[laravel::test(app = queueing_on_a_refusing_mailer)]
async fn it_goes_out_on_the_emails_queue_and_is_retried(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    remind(&app, &user).await;

    for attempt in 1..=3 {
        let queued: Vec<(String, i64)> = db::table("jobs").select(["queue", "attempts"]).get().await?;
        assert_eq!(queued, [("emails".to_owned(), attempt - 1)]);
        app.command("queue:work database --queue=emails --stop-when-empty")
            .await;
        app.travel(2.minutes());
    }

    assert_eq!(db::table("jobs").count().await?, 0);
    assert_eq!(db::table("failed_jobs").count().await?, 1);

    Ok(())
}
