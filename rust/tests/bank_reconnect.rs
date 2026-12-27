//! `email:bank-reconnect`, `email:bank-reconnect-backfill` and their job: a bank stopped syncing days
//! ago and is still broken (`SendBankReconnectEmailsCommandTest.php`).

use app::enums::{BankingConnectionStatus, BankingProvider, DripEmailType};
use app::jobs::drip::SendBankReconnectEmailJob;
use app::mail::drip::BankReconnectEmail;
use app::models::{ABANDONED_RECONNECT_GRACE_MINUTES, BankingConnection, MAX_SCHEDULED_RETRIES, User, UserMailLog};
use laravel::db;
use laravel::mail::{self, MailFake};
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

fn app_on(drip: bool, subscriptions: bool) -> Application {
    let on = |enabled: bool| if enabled { "true" } else { "false" };
    let app = app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", on(drip))
        .with_env("SUBSCRIPTIONS_ENABLED", on(subscriptions))
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .with_env("APP_URL", "https://app.test")
        .create();
    // Frozen, so a connection broken a fixed number of days ago can't drift across the edge of a
    // reminder's window mid-test.
    app.travel_to("2026-06-15T12:00:00Z".parse::<Timestamp>().expect("an instant"));

    app
}

fn with_drip_emails() -> Application {
    app_on(true, false)
}

fn without_drip_emails() -> Application {
    app_on(false, false)
}

fn with_subscriptions() -> Application {
    app_on(true, true)
}

fn days_ago(days: i64) -> Timestamp {
    laravel::now().timestamp() - (days * 24).hours()
}

/// `brokenConnection()`: an expired Enable Banking connection of its own user's that broke `days` ago.
async fn broken_connection(days: i64) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory().expired() { broken_at: Some(days_ago(days)) }).await
}

async fn broken_bank_of(user: &User, bank: &str, days: i64) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory().expired() {
        user_id: user.id,
        aspsp_name: bank,
        broken_at: Some(days_ago(days)),
    })
    .await
}

/// Indexa Capital, whose key was refused until the sync gave up.
async fn broken_broker_of(user: &User) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory().api_key_provider(BankingProvider::IndexaCapital).error() {
        user_id: user.id,
        aspsp_name: "Indexa Capital",
        broken_at: Some(days_ago(3)),
        consecutive_sync_failures: MAX_SCHEDULED_RETRIES,
    })
    .await
}

async fn owner(connection: &BankingConnection) -> laravel::Result<User> {
    Ok(User::find(connection.user_id).await?.expect("the owner"))
}

async fn turn(connection: &BankingConnection, status: BankingConnectionStatus) -> laravel::Result<()> {
    update!(BankingConnection::query().filter(BankingConnection::id.eq(connection.id)) { status }).await?;

    Ok(())
}

async fn send(app: &Application, connections: &[&BankingConnection]) -> laravel::Result<()> {
    app.job(SendBankReconnectEmailJob {
        user: owner(connections[0]).await?,
        steps_by_connection: connections.iter().map(|connection| (connection.id, 3)).collect(),
    })
    .await
    .assert_succeeded();

    Ok(())
}

async fn remind(app: &Application) {
    app.command("email:bank-reconnect").await.assert_successful();
}

/// What each queued reminder is about: its connections and their steps.
fn queued(queue: &QueueFake) -> Vec<Vec<(laravel::str::Uuid, i64)>> {
    queue
        .pushed::<SendBankReconnectEmailJob>()
        .iter()
        .map(|pushed| pushed.job().steps_by_connection.clone().into_iter().collect())
        .collect()
}

fn sent(fake: &MailFake) -> usize {
    fake.queued::<BankReconnectEmail>().len()
}

async fn logged(user: laravel::str::Uuid) -> laravel::Result<Vec<String>> {
    let mut identifiers = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user) & UserMailLog::email_type.eq(DripEmailType::BankReconnect))
        .pluck(UserMailLog::email_identifier)
        .await?;
    identifiers.sort();

    Ok(identifiers)
}

fn identifier(connection: &BankingConnection, step: i64) -> String {
    let broken_at = connection.broken_at.expect("a broken connection").to_string();

    format!("{}:{}:{step}d", connection.id, &broken_at[..10])
}

#[laravel::test(app = with_drip_emails)]
async fn it_queues_the_reminder_for_each_step_once_its_day_has_come(app: Application) -> laravel::Result<()> {
    for (days, step) in [(3, 3), (9, 3), (10, 10), (16, 10)] {
        let queue = queue::fake();
        let connection = broken_connection(days).await?;

        remind(&app).await;

        assert_eq!(queued(&queue), [[(connection.id, step)]], "{days} days in");
        connection.delete().await?;
    }

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_nothing_before_the_first_step_or_after_the_last_window(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for days in [2, 17, 60] {
        broken_connection(days).await?;
    }

    remind(&app).await;

    queue.assert_not_pushed::<SendBankReconnectEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_keeps_reminding_about_a_connection_whose_reconnect_was_left_at_the_bank(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let connection = broken_connection(3).await?;
    turn(&connection, BankingConnectionStatus::Pending).await?;
    app.travel(ABANDONED_RECONNECT_GRACE_MINUTES.minutes());

    remind(&app).await;

    assert_eq!(queued(&queue), [[(connection.id, 3)]]);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_alone_an_errored_connection_the_scheduled_sync_is_still_retrying(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(BankingConnection::factory().error() {
        broken_at: Some(days_ago(3)),
        consecutive_sync_failures: 1_u8,
    })
    .await?;

    remind(&app).await;

    queue.assert_not_pushed::<SendBankReconnectEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_reminds_about_an_errored_connection_that_ran_out_of_retries(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(BankingConnection::factory().error() {
        broken_at: Some(days_ago(3)),
        consecutive_sync_failures: MAX_SCHEDULED_RETRIES,
    })
    .await?;

    remind(&app).await;

    queue.assert_pushed_times::<SendBankReconnectEmailJob>(1);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_alone_a_bank_the_user_already_connected_afresh(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let broken = broken_connection(3).await?;
    create!(BankingConnection::factory() { user_id: broken.user_id, aspsp_name: broken.aspsp_name.clone() }).await?;

    remind(&app).await;

    queue.assert_not_pushed::<SendBankReconnectEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_still_reminds_when_the_active_connection_is_to_a_different_bank(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let broken = broken_connection(3).await?;
    create!(BankingConnection::factory() { user_id: broken.user_id, aspsp_name: "Another Bank" }).await?;

    remind(&app).await;

    queue.assert_pushed_times::<SendBankReconnectEmailJob>(1);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_the_shared_demo_account_out_of_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let demo = create!(User::factory() { email: "demo@whisper.money" }).await?;
    broken_bank_of(&demo, "BBVA", 3).await?;

    remind(&app).await;

    queue.assert_not_pushed::<SendBankReconnectEmailJob>();

    Ok(())
}

#[laravel::test(app = without_drip_emails)]
async fn it_does_nothing_when_drip_emails_are_disabled(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    broken_connection(3).await?;

    remind(&app).await;

    queue.assert_not_pushed::<SendBankReconnectEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_each_step_once_however_many_days_the_command_runs(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = broken_connection(3).await?;

    for _ in 0..15 {
        remind(&app).await;
        app.travel(24.hours());
    }

    assert_eq!(sent(&fake), 2);
    assert_eq!(
        logged(connection.user_id).await?,
        [identifier(&connection, 10), identifier(&connection, 3)]
    );

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_bundles_every_bank_of_a_user_due_at_the_same_step_into_one_email(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    broken_bank_of(&user, "BBVA", 3).await?;
    broken_bank_of(&user, "ING", 3).await?;
    broken_connection(3).await?;

    remind(&app).await;

    assert_eq!(sent(&fake), 2);
    fake.assert_queued_where::<BankReconnectEmail>(|mail| {
        let html = mail.html().unwrap_or_default();
        mail.subject() == "Your banks have stopped syncing"
            && html.contains("Reconnect BBVA")
            && html.contains("Reconnect ING")
    });
    assert_eq!(logged(user.id).await?.len(), 2);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_one_email_covering_banks_at_different_steps_worded_as_a_follow_up(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    let recent = broken_bank_of(&user, "BBVA", 3).await?;
    let older = broken_bank_of(&user, "ING", 10).await?;

    remind(&app).await;

    assert_eq!(sent(&fake), 1);
    fake.assert_queued_where::<BankReconnectEmail>(|mail| mail.subject() == "Your banks are still not syncing");
    let mut covered = vec![identifier(&recent, 3), identifier(&older, 10)];
    covered.sort();
    assert_eq!(logged(user.id).await?, covered);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_out_a_bank_already_reminded_at_this_step_and_sends_about_the_rest(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    let reminded = broken_bank_of(&user, "BBVA", 3).await?;
    let new = broken_bank_of(&user, "ING", 3).await?;
    send(&app, &[&reminded]).await?;

    send(&app, &[&reminded, &new]).await?;

    assert_eq!(sent(&fake), 2);
    fake.assert_queued_where::<BankReconnectEmail>(|mail| {
        mail.subject() == "ING has stopped syncing" && !mail.html().unwrap_or_default().contains("BBVA")
    });

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_the_email_and_logs_it_keyed_on_the_connection_the_breakage_and_the_step(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = broken_connection(3).await?;

    send(&app, &[&connection]).await?;

    assert_eq!(sent(&fake), 1);
    assert_eq!(logged(connection.user_id).await?, [identifier(&connection, 3)]);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_reminds_again_when_the_connection_breaks_a_second_time(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = broken_connection(3).await?;
    send(&app, &[&connection]).await?;

    update!(BankingConnection::query().filter(BankingConnection::id.eq(connection.id)) {
        broken_at: Some(laravel::now().timestamp() + (100 * 24).hours()),
    })
    .await?;
    app.travel((103 * 24).hours());
    send(&app, &[&connection]).await?;

    assert_eq!(sent(&fake), 2);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_once_the_user_has_reconnected(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = broken_connection(3).await?;
    turn(&connection, BankingConnectionStatus::Active).await?;

    send(&app, &[&connection]).await?;

    assert_eq!(sent(&fake), 0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_once_the_user_has_disconnected_the_bank(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = broken_connection(3).await?;
    update!(BankingConnection::query().filter(BankingConnection::id.eq(connection.id)) {
        deleted_at: Some(laravel::now().timestamp()),
    })
    .await?;

    send(&app, &[&connection]).await?;

    assert_eq!(sent(&fake), 0);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn it_only_reaches_users_whose_plan_lets_them_reconnect(app: Application) -> laravel::Result<()> {
    for (status, mails) in [(Some("active"), 1), (Some("trialing"), 1), (None, 0)] {
        let fake = mail::fake();
        let user = match status {
            Some(status) => User::factory().subscribed(status).create().await?,
            None => User::factory().create().await?,
        };
        let connection = broken_bank_of(&user, "BBVA", 3).await?;

        send(&app, &[&connection]).await?;

        assert_eq!(sent(&fake), mails, "{status:?}");
    }

    Ok(())
}

/// Not a PHP test: there a credential is only decrypted when something reads it.
#[laravel::test(app = with_drip_emails)]
async fn a_credential_that_cant_be_read_keeps_nobody_from_being_reminded(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    let unreadable = broken_broker_of(&user).await?;
    broken_connection(12).await?;
    db::table("banking_connections")
        .filter(db::col("id").eq(unreadable.id))
        .update(db::values! { api_token: "not encrypted" })
        .await?;
    app.travel((9 * 24).hours());

    backfill(&app, "", "Queued 2 email(s) covering 2 connection(s).").await;

    assert_eq!(sent(&fake), 2);

    Ok(())
}

/// The subject and the HTML of the reminder about `banking_connections`.
async fn written(
    user: &User,
    banking_connections: Vec<BankingConnection>,
    is_follow_up: bool,
) -> laravel::Result<(String, String)> {
    let fake = mail::fake();
    mail::to(&user.email)
        .send(BankReconnectEmail {
            user: user.clone(),
            banking_connections: banking_connections.iter().map(BankingConnection::health).collect(),
            is_follow_up,
        })
        .await?;
    let sent = fake.sent::<BankReconnectEmail>();
    let email = sent.first().expect("the reminder");

    Ok((email.subject().to_owned(), email.html().unwrap_or_default().to_owned()))
}

#[laravel::test(app = with_drip_emails)]
async fn it_links_an_enable_banking_connection_straight_to_its_reconnect_flow(
    _app: Application,
) -> laravel::Result<()> {
    let connection = broken_connection(3).await?;
    let link = format!(
        "https://app.test/open-banking/connections/{}/reconnect?utm_source=drip",
        connection.id
    );

    let (_, html) = written(&owner(&connection).await?, vec![connection], false).await?;

    assert!(html.contains(&link));
    assert!(html.contains("utm_campaign=bank-reconnect"));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_links_an_api_key_provider_to_the_connections_page_where_its_credentials_are_updated(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let (_, html) = written(&user, vec![broken_broker_of(&user).await?], false).await?;

    assert!(html.contains("https://app.test/settings/connections?utm_source=drip"));
    assert!(!html.contains("/reconnect"));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_says_the_bank_is_still_not_syncing_in_the_follow_up(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let (subject, html) = written(&user, vec![broken_bank_of(&user, "BBVA", 10).await?], true).await?;

    assert_eq!(subject, "BBVA is still not syncing");
    assert!(html.contains("BBVA is still not syncing"));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_names_every_bank_and_gives_each_its_own_button_when_several_broke(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let banks = vec![broken_bank_of(&user, "BBVA", 3).await?, broken_broker_of(&user).await?];

    let (subject, html) = written(&user, banks, false).await?;

    assert_eq!(subject, "Your banks have stopped syncing");
    assert!(html.contains("Reconnect BBVA"));
    assert!(html.contains("Review Indexa Capital"));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_is_written_in_the_reader_language(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { locale: Some("es".to_owned()) }).await?;

    let (subject, html) = written(&user, vec![broken_bank_of(&user, "BBVA", 3).await?], false).await?;

    assert_eq!(subject, "BBVA ha dejado de sincronizarse");
    assert!(html.contains("Reconectar BBVA"));

    Ok(())
}

async fn backfill(app: &Application, options: &str, says: &str) {
    let result = app.command(&format!("email:bank-reconnect-backfill{options}")).await;

    result.assert_successful();
    result.assert_error_output_contains(says);
}

#[laravel::test(app = with_drip_emails)]
async fn it_counts_without_sending_on_a_dry_run(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for days in [30, 45, 5] {
        broken_connection(days).await?;
    }

    backfill(
        &app,
        " --dry-run",
        "Broken for more than 10 days and not reconnected: 2 connection(s).",
    )
    .await;
    backfill(
        &app,
        " --dry-run",
        "Would queue 2 email(s) covering 2 connection(s). Dry run: nothing was sent.",
    )
    .await;

    queue.assert_not_pushed::<SendBankReconnectEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_the_last_step_to_connections_broken_for_longer_than_it_once(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let old = broken_connection(30).await?;
    broken_connection(5).await?;

    backfill(&app, "", "Queued 1 email(s) covering 1 connection(s).").await;
    backfill(&app, "", "Queued 0 email(s) covering 0 connection(s).").await;

    assert_eq!(sent(&fake), 1);
    assert_eq!(logged(old.user_id).await?, [identifier(&old, 10)]);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_a_connection_the_daily_run_already_reminded_at_the_last_step(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    broken_connection(12).await?;
    remind(&app).await;

    backfill(&app, "", "Queued 0 email(s) covering 0 connection(s).").await;

    assert_eq!(sent(&fake), 1);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_is_part_of_email_test(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();

    app.command("email:test bank-reconnect-test@example.com")
        .await
        .assert_successful();

    fake.assert_sent_times::<BankReconnectEmail>(2);

    Ok(())
}
