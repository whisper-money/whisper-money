//! `email:inactive-no-bank` and its job: a week since the last visit, to an onboarded reader with
//! no bank connected (`SendInactiveNoBankEmailsCommandTest.php`, and the rows of
//! `NudgeCooldownTest.php` and `SharedAccountsExcludedFromMetricsTest.php` about it).

use app::enums::DripEmailType;
use app::jobs::drip::SendInactiveNoBankEmailJob;
use app::mail::drip::InactiveNoBankEmail;
use app::models::{BankingConnection, User, UserMailLog, UserSetting};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

fn with_drip_emails() -> Application {
    app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", "true")
        .create()
}

fn without_drip_emails() -> Application {
    app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", "false")
        .create()
}

fn days_ago(days: i64) -> Timestamp {
    laravel::now().timestamp() - (days * 24).hours()
}

/// `dormantUser()`: onboarded, last seen `days` days ago.
async fn dormant_user(days: i64) -> laravel::Result<User> {
    create!(User::factory().onboarded() { last_active_at: Some(days_ago(days)) }).await
}

fn dormant_on(user: &User) -> String {
    user.last_active_at.expect("a last visit").to_string()[..10].to_owned()
}

async fn send(app: &Application, user: User, dormant_on: String) {
    app.job(SendInactiveNoBankEmailJob { user, dormant_on })
        .await
        .assert_succeeded();
}

async fn run_command(app: &Application) {
    app.command("email:inactive-no-bank").await.assert_successful();
}

async fn logs_of(user: &User) -> laravel::Result<Vec<UserMailLog>> {
    UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id))
        .get()
        .await
}

#[laravel::test(app = with_drip_emails)]
async fn it_queues_the_email_for_an_onboarded_user_with_no_bank_who_went_quiet_a_week_ago(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = dormant_user(7).await?;

    run_command(&app).await;

    let expected = dormant_on(&user);
    queue.assert_pushed_where::<SendInactiveNoBankEmailJob>(|job| job.user.id == user.id && job.dormant_on == expected);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_dormant_users_who_have_a_bank_connected(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = dormant_user(7).await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveNoBankEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_users_who_were_active_within_the_last_week(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    dormant_user(2).await?;
    dormant_user(6).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveNoBankEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_dormant_users_without_a_bank_who_never_finished_onboarding(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(User::factory().not_onboarded() { last_active_at: Some(days_ago(7)) }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveNoBankEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_users_whose_activity_was_never_recorded(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(User::factory().onboarded() { last_active_at: None }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveNoBankEmailJob>();

    Ok(())
}

#[laravel::test(app = without_drip_emails)]
async fn it_queues_no_inactive_no_bank_email_when_drip_emails_are_disabled(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    dormant_user(7).await?;

    let result = app.command("email:inactive-no-bank").await;

    result.assert_successful();
    result.assert_error_output_contains("Drip emails are disabled. Nothing to do.");
    queue.assert_not_pushed::<SendInactiveNoBankEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_queue_the_inactive_no_bank_email_again_on_a_same_day_re_run(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;

    run_command(&app).await;
    let again = app.command("email:inactive-no-bank").await;

    again.assert_error_output_contains("Queued 0 inactive_no_bank email(s).");
    fake.assert_queued_times::<InactiveNoBankEmail>(1);
    assert_eq!(logs_of(&user).await?.len(), 1);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_the_email_and_records_a_mail_log_keyed_on_the_dormancy_date(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;
    let episode = dormant_on(&user);

    send(&app, user.clone(), episode.clone()).await;

    fake.assert_queued::<InactiveNoBankEmail>();
    let logs = logs_of(&user).await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].email_identifier, episode);
    assert_eq!(logs[0].email_type, DripEmailType::InactiveNoBank);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_again_for_a_later_dormancy_episode(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;
    send(&app, user.clone(), dormant_on(&user)).await;

    // The user came back and went quiet again: a new episode, so a new email.
    update!(User::query().filter(User::id.eq(user.id)) { last_active_at: Some(days_ago(3)) }).await?;
    let user = User::find(user.id).await?.expect("the user");
    send(&app, user.clone(), dormant_on(&user)).await;

    fake.assert_queued_times::<InactiveNoBankEmail>(2);
    assert_eq!(logs_of(&user).await?.len(), 2);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_the_inactive_no_bank_email_once_the_user_has_connected_a_bank(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    send(&app, user.clone(), dormant_on(&user)).await;

    fake.assert_queued_times::<InactiveNoBankEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_the_inactive_no_bank_email_once_the_user_has_come_back(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;
    let episode = dormant_on(&user);

    // The user opened the app between the command queueing this and it running.
    update!(User::query().filter(User::id.eq(user.id)) { last_active_at: Some(laravel::now().timestamp()) }).await?;
    let user = User::find(user.id).await?.expect("the user");
    send(&app, user.clone(), episode).await;

    fake.assert_queued_times::<InactiveNoBankEmail>(0);
    assert!(logs_of(&user).await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_when_the_user_turned_the_reminder_off(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;
    create!(UserSetting::factory() { user_id: user.id, notify_on_inactive_no_bank: false }).await?;

    send(&app, user.clone(), dormant_on(&user)).await;

    fake.assert_queued_times::<InactiveNoBankEmail>(0);
    assert!(logs_of(&user).await?.is_empty());

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_still_sends_when_the_user_has_no_settings_row_at_all(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_user(7).await?;
    let settings = UserSetting::query()
        .filter(UserSetting::user_id.eq(user.id))
        .exists()
        .await?;
    assert!(!settings);

    send(&app, user.clone(), dormant_on(&user)).await;

    fake.assert_queued::<InactiveNoBankEmail>();

    Ok(())
}

async fn rendered() -> laravel::Result<laravel::mail::Email> {
    let user = User::factory().create().await?;

    mail::render(InactiveNoBankEmail { user })
}

async fn rendered_html() -> laravel::Result<String> {
    Ok(rendered().await?.html().expect("an HTML part").to_owned())
}

#[laravel::test]
async fn it_links_to_the_notification_settings_so_the_user_can_opt_out(_app: Application) -> laravel::Result<()> {
    let html = rendered_html().await?;

    assert!(html.contains(&format!(
        "{}?utm_source=drip&amp;utm_medium=email&amp;utm_campaign=inactive-no-bank&amp;utm_content=notification-settings",
        laravel::url::to("/settings/notifications")
    )));
    // A reminder the reader manages in their settings, not marketing.
    assert!(
        !rendered()
            .await?
            .headers()
            .iter()
            .any(|(name, _)| name == "List-Unsubscribe")
    );

    Ok(())
}

#[laravel::test]
async fn it_points_its_button_at_the_dashboard_and_offers_connecting_a_bank_as_a_link(
    _app: Application,
) -> laravel::Result<()> {
    let html = rendered_html().await?;

    assert!(html.contains(&format!("{}?", laravel::url::to("/dashboard"))));
    assert!(html.contains(&format!("{}?", laravel::url::to("/settings/connections"))));

    Ok(())
}

#[laravel::test]
async fn it_tags_the_inactive_no_bank_links_so_the_clicks_are_attributable_in_posthog(
    _app: Application,
) -> laravel::Result<()> {
    let html = rendered_html().await?;

    for tag in [
        "utm_source=drip",
        "utm_medium=email",
        "utm_campaign=inactive-no-bank",
        "utm_content=dashboard",
        "utm_content=connect-bank",
    ] {
        assert!(html.contains(tag), "no {tag}");
    }

    Ok(())
}

/// `NudgeCooldownTest.php`: a monthly summary reminder yesterday holds this one back too.
#[laravel::test(app = with_drip_emails)]
async fn it_works_the_other_way_round_too(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().onboarded().create().await?;
    create!(UserMailLog {
        user_id: user.id,
        email_type: DripEmailType::MonthlySummaryReminder,
        email_identifier: "seed-monthly_summary_reminder",
        sent_at: days_ago(1),
    })
    .await?;

    send(&app, user, laravel::now().date().to_string()).await;

    fake.assert_queued_times::<InactiveNoBankEmail>(0);

    Ok(())
}

/// `SharedAccountsExcludedFromMetricsTest.php`: the press account's inbox is nobody's.
#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_drip_emails_to_a_shared_account(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(User::factory().onboarded() {
        email: "prensa@whisper.money",
        last_active_at: Some(days_ago(7)),
    })
    .await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveNoBankEmailJob>();

    Ok(())
}

/// The command reads its audience 100 users at a time, by UUID: none is skipped or read twice
/// across a page boundary.
#[laravel::test(app = with_drip_emails)]
async fn it_queues_every_dormant_reader_across_pages(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for _ in 0..205 {
        dormant_user(7).await?;
    }

    let result = app.command("email:inactive-no-bank").await;

    result.assert_error_output_contains("Queued 205 inactive_no_bank email(s).");
    let mut users: Vec<_> = queue
        .pushed::<SendInactiveNoBankEmailJob>()
        .iter()
        .map(|pushed| pushed.job().user.id)
        .collect();
    users.sort();
    users.dedup();
    assert_eq!(users.len(), 205);

    Ok(())
}
