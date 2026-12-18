//! The onboarding drip's commands: `email:paywall-follow-up`, the morning run that follows up on
//! readers stuck at the paywall (`SendPaywallFollowUpEmailsCommandTest.php`), and
//! `email:test-scheduled-drip`, which queues the drip for one user by hand
//! (`TestScheduledDripEmailCommandTest.php`).

use app::enums::DripEmailType;
use app::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendPromoCodeEmailJob,
    SendWelcomeEmailJob,
};
use app::mail::drip::PaywallFollowUpEmail;
use app::models::{BankingConnection, User, UserMailLog, UserSetting};
use laravel::mail;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

/// The command queues its jobs on the sync connection, so they send their mail as they're queued.
fn with_drip_emails() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", "true")
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .create()
}

fn without_drip_emails() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", "false")
        .create()
}

fn days_ago(days: i64) -> Timestamp {
    laravel::now().timestamp() - (days * 24).hours()
}

/// `stuckPaywallUser()`: onboarded yesterday, saw the paywall, no plan.
async fn stuck_paywall_user() -> laravel::Result<User> {
    create!(User::factory().paywall_seen() { onboarded_at: Some(days_ago(1)) }).await
}

async fn follow_up(app: &Application) {
    app.command("email:paywall-follow-up").await.assert_successful();
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_the_follow_up_email_to_users_onboarded_yesterday_who_saw_the_paywall_and_have_no_pro_plan(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = stuck_paywall_user().await?;

    follow_up(&app).await;

    fake.assert_queued_to::<PaywallFollowUpEmail>(user.email.as_str());
    let logged = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id) & UserMailLog::email_type.eq(DripEmailType::PaywallFollowUp))
        .exists()
        .await?;
    assert!(logged);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_to_users_who_onboarded_today_or_earlier_than_yesterday(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    create!(User::factory().paywall_seen() { onboarded_at: Some(laravel::now().timestamp()) }).await?;
    create!(User::factory().paywall_seen() { onboarded_at: Some(days_ago(2)) }).await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_to_users_who_never_connected_a_bank(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = stuck_paywall_user().await?;

    follow_up(&app).await;

    fake.assert_queued_to::<PaywallFollowUpEmail>(user.email.as_str());

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_still_sends_to_users_who_connected_a_bank(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = stuck_paywall_user().await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    follow_up(&app).await;

    fake.assert_queued_to::<PaywallFollowUpEmail>(user.email.as_str());

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_to_users_who_picked_the_free_plan_from_the_pricing_page(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = create!(User::factory() {
        onboarded_at: Some(days_ago(1)),
        signup_plan: Some("free".to_owned()),
        paywall_seen_at: Some(days_ago(1)),
    })
    .await?;

    follow_up(&app).await;

    fake.assert_queued_to::<PaywallFollowUpEmail>(user.email.as_str());

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_to_users_who_never_saw_the_paywall(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    create!(User::factory() { onboarded_at: Some(days_ago(1)), paywall_seen_at: None }).await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_to_the_shared_demo_account(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    create!(User::factory().paywall_seen() {
        email: "demo@whisper.money",
        onboarded_at: Some(days_ago(1)),
    })
    .await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_to_users_who_opted_out_of_marketing_emails(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = stuck_paywall_user().await?;
    create!(UserSetting::factory() { user_id: user.id, notify_marketing: false }).await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_to_users_with_a_pro_plan(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    create!(User::factory().paywall_seen().subscribed("active") { onboarded_at: Some(days_ago(1)) }).await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_the_email_twice_to_the_same_user(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = stuck_paywall_user().await?;
    create!(UserMailLog::factory().of_type(DripEmailType::PaywallFollowUp) { user_id: user.id }).await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);
    let logs = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id) & UserMailLog::email_type.eq(DripEmailType::PaywallFollowUp))
        .count()
        .await?;
    assert_eq!(logs, 1);

    Ok(())
}

#[laravel::test(app = without_drip_emails)]
async fn it_does_nothing_when_drip_emails_are_disabled(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    stuck_paywall_user().await?;

    follow_up(&app).await;

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

fn at(offset: laravel::time::Span) -> String {
    (laravel::now().timestamp() + offset)
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string()
}

#[laravel::test]
async fn it_queues_the_five_drip_emails_for_the_user_on_their_delays(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let queue = queue::fake();
    let user = create!(User::factory() { email: "drip@example.test" }).await?;

    let result = app.command("email:test-scheduled-drip drip@example.test").await;

    result
        .assert_successful()
        .assert_error_output_contains("Scheduling drip emails for user 'drip@example.test'...")
        .assert_error_output_contains("Drip emails have been scheduled successfully!");
    for (email, offset) in [
        ("Welcome", at(30.minutes())),
        ("Onboarding Reminder", at(24.hours())),
        ("Promo Code", at(24.hours())),
        ("Import Help", at(24.hours())),
        ("Feedback", at(120.hours())),
    ] {
        assert!(
            result
                .output()
                .lines()
                .any(|row| row.contains(email) && row.contains(&offset)),
            "no row for {email} at {offset}:\n{}",
            result.output()
        );
    }

    assert!(
        queue
            .pushed::<SendWelcomeEmailJob>()
            .iter()
            .all(|p| p.job().user.id == user.id && p.delay() == 30.minutes())
    );
    assert!(
        queue
            .pushed::<SendOnboardingReminderEmailJob>()
            .iter()
            .all(|p| p.job().user.id == user.id && p.delay() == 1.days())
    );
    assert!(
        queue
            .pushed::<SendPromoCodeEmailJob>()
            .iter()
            .all(|p| p.job().user.id == user.id && p.delay() == 1.days())
    );
    assert!(
        queue
            .pushed::<SendImportHelpEmailJob>()
            .iter()
            .all(|p| p.job().user.id == user.id && p.delay() == 1.days())
    );
    assert!(
        queue
            .pushed::<SendFeedbackEmailJob>()
            .iter()
            .all(|p| p.job().user.id == user.id && p.delay() == 5.days())
    );
    assert_eq!(pushed_count(&queue), 5);

    Ok(())
}

fn pushed_count(queue: &queue::QueueFake) -> usize {
    queue.pushed::<SendWelcomeEmailJob>().len()
        + queue.pushed::<SendOnboardingReminderEmailJob>().len()
        + queue.pushed::<SendPromoCodeEmailJob>().len()
        + queue.pushed::<SendImportHelpEmailJob>().len()
        + queue.pushed::<SendFeedbackEmailJob>().len()
}

#[laravel::test]
async fn it_fails_for_an_email_no_user_has(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();

    app.command("email:test-scheduled-drip nobody@example.test")
        .await
        .assert_failed()
        .assert_error_output_contains("User with email 'nobody@example.test' not found.");

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn it_keeps_the_users_mail_logs_without_force(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = create!(User::factory() { email: "drip@example.test" }).await?;
    create!(UserMailLog::factory().of_type(DripEmailType::Welcome) { user_id: user.id }).await?;

    app.command("email:test-scheduled-drip drip@example.test")
        .await
        .assert_successful()
        .assert_error_output_missing("Deleted");

    let logs = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id))
        .count()
        .await?;
    assert_eq!(logs, 1);

    Ok(())
}

#[laravel::test]
async fn it_deletes_only_the_onboarding_drip_mail_logs_with_force(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = create!(User::factory() { email: "drip@example.test" }).await?;
    let other = User::factory().create().await?;
    for email_type in [
        DripEmailType::Welcome,
        DripEmailType::PromoCode,
        DripEmailType::Feedback,
    ] {
        create!(UserMailLog::factory().of_type(email_type) { user_id: user.id }).await?;
    }
    let kept = create!(UserMailLog::factory().of_type(DripEmailType::MonthlySummary) { user_id: user.id }).await?;
    create!(UserMailLog::factory().of_type(DripEmailType::Welcome) { user_id: other.id }).await?;

    app.command("email:test-scheduled-drip drip@example.test --force")
        .await
        .assert_successful()
        .assert_error_output_contains("Deleted 3 mail log(s) for user 'drip@example.test'.");

    let left: Vec<_> = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id))
        .get()
        .await?
        .into_iter()
        .map(|log| log.id)
        .collect();
    assert_eq!(left, [kept.id]);
    let others = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(other.id))
        .count()
        .await?;
    assert_eq!(others, 1);
    assert_eq!(pushed_count(&queue), 5);

    Ok(())
}

#[laravel::test]
async fn it_says_nothing_about_deleting_with_force_when_there_was_nothing_to_delete(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    create!(User::factory() { email: "drip@example.test" }).await?;

    app.command("email:test-scheduled-drip drip@example.test --force")
        .await
        .assert_successful()
        .assert_error_output_missing("Deleted");

    Ok(())
}
