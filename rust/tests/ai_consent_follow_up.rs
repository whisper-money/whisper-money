//! The follow-up email two days after a deliberate AI opt-in.

use app::enums::DripEmailType;
use app::jobs::drip::SendAiConsentFollowUpEmailJob;
use app::mail::drip::AiConsentFollowUpEmail;
use app::models::{AiConsent, User, UserMailLog};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

fn days_ago(days: i64) -> laravel::time::Timestamp {
    laravel::now().timestamp() - (days * 24).hours()
}

async fn user_with_consent(signed_up_days_ago: i64, accepted_days_ago: i64) -> laravel::Result<User> {
    let user = create!(User::factory() { created_at: Some(days_ago(signed_up_days_ago)) }).await?;
    create!(AiConsent::factory() { user_id: user.id, accepted_at: days_ago(accepted_days_ago) }).await?;

    Ok(user)
}

#[laravel::test]
async fn it_queues_the_follow_up_for_a_post_onboarding_consent_two_days_old(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let queue = queue::fake();
    let user = user_with_consent(10, 2).await?;

    app.command("email:ai-consent-follow-up").await.assert_successful();

    queue.assert_pushed_where::<SendAiConsentFollowUpEmailJob>(|job| job.user.id == user.id);

    Ok(())
}

#[laravel::test]
async fn it_leaves_out_consents_outside_two_days_after_a_deliberate_opt_in(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let queue = queue::fake();
    // During the onboarding; exactly three days after signing up (not more); one day old; three.
    for (signed_up, accepted) in [(2, 2), (5, 2), (10, 1), (10, 3)] {
        user_with_consent(signed_up, accepted).await?;
    }

    app.command("email:ai-consent-follow-up").await.assert_successful();

    queue.assert_not_pushed::<SendAiConsentFollowUpEmailJob>();

    Ok(())
}

#[laravel::test]
async fn it_skips_a_deleted_user_without_holding_back_the_rest(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let queue = queue::fake();
    let mut deleted = user_with_consent(10, 2).await?;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    let live = user_with_consent(10, 2).await?;

    app.command("email:ai-consent-follow-up").await.assert_successful();

    queue.assert_pushed_times::<SendAiConsentFollowUpEmailJob>(1);
    queue.assert_pushed_where::<SendAiConsentFollowUpEmailJob>(|job| job.user.id == live.id);

    Ok(())
}

#[laravel::test]
async fn it_skips_a_revoked_consent(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let queue = queue::fake();
    let user = user_with_consent(10, 2).await?;
    user.revoke_ai_consent().await?;

    app.command("email:ai-consent-follow-up").await.assert_successful();

    queue.assert_not_pushed::<SendAiConsentFollowUpEmailJob>();

    Ok(())
}

fn app_without_drip_emails() -> Application {
    app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", "false")
        .create()
}

#[laravel::test(app = app_without_drip_emails)]
async fn it_does_nothing_when_drip_emails_are_off(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let queue = queue::fake();
    user_with_consent(10, 2).await?;

    app.command("email:ai-consent-follow-up")
        .await
        .assert_successful()
        .assert_error_output_contains("Drip emails are disabled");

    queue.assert_not_pushed::<SendAiConsentFollowUpEmailJob>();

    Ok(())
}

#[laravel::test]
async fn it_sends_the_email_once_and_logs_it(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;

    for _ in 0..2 {
        app.job(SendAiConsentFollowUpEmailJob { user: user.clone() })
            .await
            .assert_succeeded();
    }

    fake.assert_queued_times::<AiConsentFollowUpEmail>(1);
    let logs = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].email_type, DripEmailType::AiConsentFollowUp);

    Ok(())
}

#[laravel::test]
async fn it_is_not_sent_once_the_consent_is_gone(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;

    app.job(SendAiConsentFollowUpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<AiConsentFollowUpEmail>(0);

    Ok(())
}

/// The queued mail renders in the reader's own language.
#[laravel::test]
async fn it_renders_in_the_readers_language_with_its_link_and_unsubscribe(_app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = create!(User::factory() { name: "Ada", locale: Some("es".to_owned()) }).await?;

    mail::to("ada@example.com")
        .queue(AiConsentFollowUpEmail::new(user)?)
        .await?;

    let mail = fake.queued::<AiConsentFollowUpEmail>().remove(0);
    let html = mail.html().expect("an HTML part");
    assert_eq!(mail.subject(), "Ponemos la IA a trabajar en tus finanzas");
    assert!(html.contains("Tu asistente de IA está trabajando duro, Ada"));
    assert!(html.contains("category_source=ai"));
    assert!(html.contains("Dejar de recibir novedades y ofertas"));
    assert!(
        mail.headers()
            .iter()
            .any(|(name, value)| name == "List-Unsubscribe" && value.contains("/unsubscribe/marketing/"))
    );

    Ok(())
}

#[laravel::test]
async fn it_is_not_sent_again_to_a_reader_who_already_got_it(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;
    create!(UserMailLog {
        user_id: user.id,
        email_type: DripEmailType::AiConsentFollowUp,
        email_identifier: DripEmailType::AiConsentFollowUp.as_str(),
        sent_at: laravel::now().timestamp(),
    })
    .await?;

    app.job(SendAiConsentFollowUpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<AiConsentFollowUpEmail>(0);

    Ok(())
}
