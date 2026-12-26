//! The onboarding drip: what signing up queues (`ScheduleDripEmailsListenerTest.php`) and when each
//! job sends its email (`Jobs/Drip/*Test.php`).

use app::enums::DripEmailType;
use app::events::Registered;
use app::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendPaywallFollowUpEmailJob,
    SendPromoCodeEmailJob, SendWelcomeEmailJob,
};
use app::mail::drip::{ImportHelpEmail, OnboardingReminderEmail, PaywallFollowUpEmail, PromoCodeEmail, WelcomeEmail};
use app::models::{Label, Transaction, User, UserMailLog, UserSetting};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue::{self, Job, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

fn with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

fn without_drip_emails() -> Application {
    app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", "false")
        .create()
}

/// `giveOnboardingEstimates()`: transactions under the user's "Estimate" label.
async fn give_onboarding_estimates(user: &User, count: usize) -> laravel::Result<()> {
    let estimate = create!(Label::factory().estimate() { user_id: user.id }).await?;
    for _ in 0..count {
        create!(Transaction::factory() { user_id: user.id })
            .await?
            .attach_labels([estimate.id])
            .await?;
    }

    Ok(())
}

async fn give_transaction(user: &User) -> laravel::Result<()> {
    create!(Transaction::factory() { user_id: user.id }).await?;

    Ok(())
}

fn pushed_for<J: Job>(queue: &QueueFake, user: &User, user_of: impl Fn(&J) -> &User) -> bool {
    queue
        .pushed::<J>()
        .iter()
        .any(|pushed| user_of(pushed.job()).id == user.id)
}

#[laravel::test]
async fn all_drip_email_jobs_are_dispatched_when_user_registers(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;

    Registered { user: user.clone() }.dispatch().await?;

    assert!(pushed_for::<SendWelcomeEmailJob>(&queue, &user, |job| &job.user));
    assert!(pushed_for::<SendOnboardingReminderEmailJob>(&queue, &user, |job| &job.user));
    queue.assert_not_pushed::<SendPromoCodeEmailJob>();
    assert!(pushed_for::<SendImportHelpEmailJob>(&queue, &user, |job| &job.user));
    assert!(pushed_for::<SendFeedbackEmailJob>(&queue, &user, |job| &job.user));

    Ok(())
}

/// One test for PHP's three-row dataset (welcome, onboarding reminder, feedback).
#[laravel::test]
async fn drip_email_job_is_dispatched_with_delay(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;

    Registered { user }.dispatch().await?;

    assert!(queue.pushed::<SendWelcomeEmailJob>()[0].delay().as_secs() > 0);
    assert!(queue.pushed::<SendOnboardingReminderEmailJob>()[0].delay().as_secs() > 0);
    assert!(queue.pushed::<SendFeedbackEmailJob>()[0].delay().as_secs() > 0);

    Ok(())
}

#[laravel::test]
async fn all_jobs_are_dispatched_to_the_emails_queue(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;

    Registered { user }.dispatch().await?;

    assert_eq!(queue.pushed::<SendWelcomeEmailJob>()[0].queue(), "emails");
    assert_eq!(queue.pushed::<SendOnboardingReminderEmailJob>()[0].queue(), "emails");
    assert_eq!(queue.pushed::<SendImportHelpEmailJob>()[0].queue(), "emails");
    assert_eq!(queue.pushed::<SendFeedbackEmailJob>()[0].queue(), "emails");

    Ok(())
}

#[laravel::test(app = without_drip_emails)]
async fn no_drip_emails_are_dispatched_when_disabled(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;

    Registered { user }.dispatch().await?;

    queue.assert_not_pushed::<SendWelcomeEmailJob>();
    queue.assert_not_pushed::<SendOnboardingReminderEmailJob>();
    queue.assert_not_pushed::<SendPromoCodeEmailJob>();
    queue.assert_not_pushed::<SendImportHelpEmailJob>();
    queue.assert_not_pushed::<SendFeedbackEmailJob>();

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn import_help_email_is_not_sent_to_non_onboarded_users(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().not_onboarded().create().await?;

    app.job(SendImportHelpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<ImportHelpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn import_help_email_is_not_sent_to_users_with_transactions(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    give_transaction(&user).await?;

    app.job(SendImportHelpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<ImportHelpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn import_help_email_is_sent_to_users_with_only_onboarding_estimates(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    give_onboarding_estimates(&user, 3).await?;

    app.job(SendImportHelpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued::<ImportHelpEmail>();

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn promo_code_email_is_not_sent_to_non_onboarded_users(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().not_onboarded().create().await?;
    give_transaction(&user).await?;

    app.job(SendPromoCodeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<PromoCodeEmail>(0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn promo_code_email_is_not_sent_to_users_without_transactions(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;

    app.job(SendPromoCodeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<PromoCodeEmail>(0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn promo_code_email_is_not_sent_to_users_with_only_onboarding_estimates(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    give_onboarding_estimates(&user, 3).await?;

    app.job(SendPromoCodeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<PromoCodeEmail>(0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn promo_code_email_is_sent_to_users_with_real_transactions_next_to_their_estimates(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    give_onboarding_estimates(&user, 1).await?;
    give_transaction(&user).await?;

    app.job(SendPromoCodeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued::<PromoCodeEmail>();

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn paywall_follow_up_email_is_sent_to_users_who_saw_the_paywall_without_connecting_a_bank(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().paywall_seen().create().await?;
    let email = user.email.clone();

    app.job(SendPaywallFollowUpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_to::<PaywallFollowUpEmail>(email.as_str());

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn paywall_follow_up_email_is_not_sent_to_users_who_never_saw_the_paywall(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = create!(User::factory().onboarded() { paywall_seen_at: None }).await?;

    app.job(SendPaywallFollowUpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn paywall_follow_up_email_is_not_sent_to_pro_users(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory()
        .onboarded()
        .paywall_seen()
        .subscribed("active")
        .create()
        .await?;

    app.job(SendPaywallFollowUpEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<PaywallFollowUpEmail>(0);

    Ok(())
}

#[laravel::test]
async fn welcome_email_is_not_sent_to_deleted_users(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = create!(User::factory() { deleted_at: Some(laravel::now().timestamp()) }).await?;
    let id = user.id;

    app.job(SendWelcomeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued_times::<WelcomeEmail>(0);
    assert!(
        !UserMailLog::query()
            .filter(UserMailLog::user_id.eq(id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn onboarding_reminder_email_is_not_sent_to_onboarded_users(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    let id = user.id;

    app.job(SendOnboardingReminderEmailJob { user })
        .await
        .assert_succeeded();

    fake.assert_queued_times::<OnboardingReminderEmail>(0);
    let logged = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(id) & UserMailLog::email_type.eq(DripEmailType::OnboardingReminder))
        .exists()
        .await?;
    assert!(!logged);

    Ok(())
}

/// `userWithoutMarketing()`: "Product news and offers" switched off.
async fn user_without_marketing() -> laravel::Result<User> {
    let user = User::factory().create().await?;
    create!(UserSetting::factory() { user_id: user.id, notify_marketing: false }).await?;

    Ok(user)
}

#[laravel::test]
async fn it_sends_a_marketing_drip_while_the_category_is_on(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;

    app.job(SendWelcomeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued::<WelcomeEmail>();

    Ok(())
}

#[laravel::test]
async fn it_sends_no_marketing_drip_once_the_category_is_off(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = user_without_marketing().await?;

    app.job(SendWelcomeEmailJob { user }).await.assert_succeeded();

    fake.assert_nothing_sent().assert_queued_times::<WelcomeEmail>(0);

    Ok(())
}

#[laravel::test]
async fn it_leaves_an_unsent_marketing_drip_unlogged_so_it_still_goes_out_if_the_reader_changes_their_mind(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = user_without_marketing().await?;

    app.job(SendWelcomeEmailJob { user: user.clone() })
        .await
        .assert_succeeded();

    let logged = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id) & UserMailLog::email_type.eq(DripEmailType::Welcome))
        .exists()
        .await?;
    assert!(!logged);

    update!(UserSetting::query().filter(UserSetting::user_id.eq(user.id)) { notify_marketing: true }).await?;
    let user = User::find(user.id).await?.expect("the user");

    app.job(SendWelcomeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued::<WelcomeEmail>();

    Ok(())
}

#[laravel::test]
async fn it_carries_a_one_click_unsubscribe_header_and_a_footer_link_on_a_marketing_drip(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let mail = mail::render(WelcomeEmail::new(user)?)?;

    let header = |name: &str| {
        mail.headers()
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.clone())
    };
    assert!(header("List-Unsubscribe").is_some_and(|value| value.contains("unsubscribe/marketing")));
    assert_eq!(
        header("List-Unsubscribe-Post").as_deref(),
        Some("List-Unsubscribe=One-Click")
    );
    assert!(
        mail.html()
            .expect("an HTML part")
            .contains("Stop receiving news and offers")
    );

    Ok(())
}

/// `NudgeCooldownTest.php`: the welcome email is not a nudge, so a reminder sent yesterday
/// doesn't hold it back.
#[laravel::test]
async fn it_does_not_silence_operational_mail(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    create!(UserMailLog {
        user_id: user.id,
        email_type: DripEmailType::MonthlySummaryReminder,
        email_identifier: "seed-monthly_summary_reminder",
        sent_at: laravel::now().timestamp() - 24.hours(),
    })
    .await?;

    app.job(SendWelcomeEmailJob { user }).await.assert_succeeded();

    fake.assert_queued::<WelcomeEmail>();

    Ok(())
}

/// PHP's `SerializesModels` restores a soft-deleted user (`newQueryForRestoration` keeps the
/// trashed), so the job runs and stops at `canReceiveEmails()` rather than failing.
#[laravel::test]
async fn a_queued_drip_for_a_reader_who_deleted_their_account_runs_and_sends_nothing(
    _app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = create!(User::factory() { deleted_at: Some(laravel::now().timestamp()) }).await?;

    SendWelcomeEmailJob { user }.dispatch().await?;

    fake.assert_queued_times::<WelcomeEmail>(0);

    Ok(())
}
