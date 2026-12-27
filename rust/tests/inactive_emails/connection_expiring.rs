//! `email:connection-expiring` and its job: the bank consent runs out within the week
//! (`SendConnectionExpiringEmailsCommandTest.php`).

use app::enums::{BankingConnectionStatus, BankingProvider, DripEmailType};
use app::jobs::drip::SendConnectionExpiringEmailJob;
use app::mail::drip::ConnectionExpiringEmail;
use app::models::{BankingConnection, User, UserMailLog};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

fn app_on(drip: bool) -> Application {
    let app = app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", if drip { "true" } else { "false" })
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .create();
    // Frozen, so a connection a fixed number of days from expiry can't drift across the edge of
    // the warning window mid-test.
    app.travel_to("2026-06-15T12:00:00Z".parse::<Timestamp>().expect("an instant"));

    app
}

fn with_drip_emails() -> Application {
    app_on(true)
}

fn without_drip_emails() -> Application {
    app_on(false)
}

fn in_days(days: i64) -> Timestamp {
    laravel::now().timestamp() + (days * 24).hours()
}

/// `expiringConnection()`: an active Enable Banking connection whose consent runs out in `days`.
async fn expiring_connection(days: i64) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory() { valid_until: Some(in_days(days)) }).await
}

async fn owner(connection: &BankingConnection) -> laravel::Result<User> {
    Ok(User::find(connection.user_id).await?.expect("the owner"))
}

async fn send(app: &Application, banking_connection: BankingConnection) -> laravel::Result<()> {
    let user = owner(&banking_connection).await?;
    app.job(SendConnectionExpiringEmailJob {
        user,
        banking_connection,
    })
    .await
    .assert_succeeded();

    Ok(())
}

async fn reloaded(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection"))
}

async fn run_command(app: &Application) {
    app.command("email:connection-expiring").await.assert_successful();
}

async fn log_count(connection: &BankingConnection) -> laravel::Result<usize> {
    Ok(UserMailLog::query()
        .filter(UserMailLog::user_id.eq(connection.user_id))
        .get()
        .await?
        .len())
}

#[laravel::test(app = with_drip_emails)]
async fn it_queues_the_warning_for_a_connection_whose_consent_runs_out_inside_the_window(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let connection = expiring_connection(3).await?;

    let result = app.command("email:connection-expiring").await;

    result.assert_error_output_contains("Queued 1 connection-expiring email(s).");
    queue.assert_pushed_where::<SendConnectionExpiringEmailJob>(|job| {
        job.banking_connection.id == connection.id && job.user.id == connection.user_id
    });

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_alone_a_consent_with_more_than_a_week_to_run(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    expiring_connection(8).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendConnectionExpiringEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_the_already_expired_ones_to_the_sync_job_which_emails_them_itself(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    BankingConnection::factory().expired().create().await?;
    expiring_connection(-1).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendConnectionExpiringEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_ignores_connections_that_are_not_active(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for status in [
        BankingConnectionStatus::Pending,
        BankingConnectionStatus::AwaitingMapping,
        BankingConnectionStatus::Revoked,
        BankingConnectionStatus::Error,
    ] {
        create!(BankingConnection::factory() { valid_until: Some(in_days(3)), status }).await?;
    }

    run_command(&app).await;

    queue.assert_not_pushed::<SendConnectionExpiringEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_ignores_providers_that_have_no_consent_to_renew(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(BankingConnection::factory() {
        provider: BankingProvider::IndexaCapital,
        valid_until: Some(in_days(3)),
    })
    .await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendConnectionExpiringEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_leaves_the_shared_demo_account_out_of_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let demo = create!(User::factory() { email: "demo@whisper.money" }).await?;
    create!(BankingConnection::factory() { user_id: demo.id, valid_until: Some(in_days(3)) }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendConnectionExpiringEmailJob>();

    Ok(())
}

#[laravel::test(app = without_drip_emails)]
async fn it_queues_no_connection_expiring_email_when_drip_emails_are_disabled(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    expiring_connection(3).await?;

    let result = app.command("email:connection-expiring").await;

    result.assert_successful();
    result.assert_error_output_contains("Drip emails are disabled. Nothing to do.");
    queue.assert_not_pushed::<SendConnectionExpiringEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_warns_once_per_consent_window_however_many_days_the_command_runs(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = expiring_connection(6).await?;

    run_command(&app).await;
    app.travel(24.hours());
    run_command(&app).await;

    fake.assert_queued_times::<ConnectionExpiringEmail>(1);
    assert_eq!(log_count(&connection).await?, 1);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_the_email_and_records_a_mail_log_keyed_on_the_consent_window(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = expiring_connection(3).await?;

    send(&app, connection.clone()).await?;

    fake.assert_queued::<ConnectionExpiringEmail>();
    let log = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(connection.user_id))
        .first()
        .await?
        .expect("a mail log");
    let until = connection.valid_until.expect("a consent window").to_string();
    assert_eq!(log.email_type, DripEmailType::ConnectionExpiring);
    assert_eq!(log.email_identifier, format!("{}:{}", connection.id, &until[..10]));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_warns_again_once_the_next_consent_window_is_running_out(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = expiring_connection(3).await?;
    send(&app, connection.clone()).await?;

    // The user renewed, and months later that window is running out too.
    let next_window = laravel::now().checked_add(3.months())?.timestamp() + 72.hours();
    update!(BankingConnection::query().filter(BankingConnection::id.eq(connection.id)) {
        valid_until: Some(next_window),
    })
    .await?;
    app.travel_to(laravel::now().checked_add(3.months())?.timestamp());
    send(&app, reloaded(&connection).await?).await?;

    fake.assert_queued_times::<ConnectionExpiringEmail>(2);
    assert_eq!(log_count(&connection).await?, 2);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_once_the_user_has_already_renewed_the_consent(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = expiring_connection(3).await?;

    // Renewed between the command queueing the job and the queue running it.
    update!(BankingConnection::query().filter(BankingConnection::id.eq(connection.id)) {
        valid_until: Some(in_days(90)),
    })
    .await?;
    send(&app, reloaded(&connection).await?).await?;

    fake.assert_queued_times::<ConnectionExpiringEmail>(0);
    assert_eq!(log_count(&connection).await?, 0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_once_the_user_has_disconnected_the_bank(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let connection = expiring_connection(3).await?;
    update!(BankingConnection::query().filter(BankingConnection::id.eq(connection.id)) {
        deleted_at: Some(laravel::now().timestamp()),
    })
    .await?;

    send(&app, reloaded(&connection).await?).await?;

    fake.assert_queued_times::<ConnectionExpiringEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_points_its_button_at_the_reconnect_route_so_the_user_can_renew_from_the_email(
    _app: Application,
) -> laravel::Result<()> {
    let connection = expiring_connection(3).await?;
    let user = owner(&connection).await?;
    let id = connection.id;

    let mail = mail::render(ConnectionExpiringEmail {
        user,
        banking_connection: connection,
    })?;

    let reconnect = laravel::url::to(&format!("/open-banking/connections/{id}/reconnect"));
    assert!(
        mail.html()
            .expect("an HTML part")
            .contains(&format!("{reconnect}?utm_source=drip"))
    );

    Ok(())
}

/// The command reads the connections 100 at a time, by UUID: none is skipped or read twice across
/// a page boundary.
#[laravel::test(app = with_drip_emails)]
async fn it_warns_about_every_expiring_connection_across_pages(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for _ in 0..205 {
        expiring_connection(3).await?;
    }

    let result = app.command("email:connection-expiring").await;

    result.assert_error_output_contains("Queued 205 connection-expiring email(s).");
    let mut connections: Vec<_> = queue
        .pushed::<SendConnectionExpiringEmailJob>()
        .iter()
        .map(|pushed| pushed.job().banking_connection.id)
        .collect();
    connections.sort();
    connections.dedup();
    assert_eq!(connections.len(), 205);

    Ok(())
}
