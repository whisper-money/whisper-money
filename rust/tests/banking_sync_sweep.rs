//! Queuing bank syncs (`SyncRetryAndLoggingTest.php`, `SyncBankingConnectionsCommandTest.php`):
//! which connections the scheduled sweep queues and what `banking:sync` queues. The randomized
//! cross-check against PHP is `banking_sync_sweep_parity.rs`'s. No test reaches a provider.

use std::time::Duration;

use crate::support;
use app::enums::{BankingConnectionStatus, BankingSyncLogStatus, BankingSyncTrigger};
use app::jobs::banking::{SyncAllBankingConnectionsJob, SyncBankingConnectionJob};
use app::models::{BankingConnection, BankingSyncLog, MAX_SCHEDULED_RETRIES, User};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::queue::{self, Job};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

async fn onboarded() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

fn hours_ago(hours: i64) -> Timestamp {
    laravel::now().timestamp() - hours.hours()
}
async fn sweep(app: &Application, full_sync: bool) {
    app.job(SyncAllBankingConnectionsJob { full_sync })
        .await
        .assert_succeeded();
}

fn queued_ids(queue: &laravel::queue::QueueFake) -> Vec<laravel::str::Uuid> {
    queue
        .pushed::<SyncBankingConnectionJob>()
        .iter()
        .map(|job| job.banking_connection.id)
        .collect()
}

#[laravel::test]
async fn the_sweep_retries_errored_connections_until_they_spend_their_retries(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = onboarded().await?;
    let six_hours_ago = Some(hours_ago(6));
    let active = create!(BankingConnection::factory() { user_id: user.id, last_synced_at: six_hours_ago }).await?;
    let errored = create!(BankingConnection::factory().error() {
        user_id: user.id, consecutive_sync_failures: 1, last_synced_at: six_hours_ago,
    })
    .await?;
    for failures in [MAX_SCHEDULED_RETRIES, MAX_SCHEDULED_RETRIES + 1] {
        create!(BankingConnection::factory().error() {
            user_id: user.id, consecutive_sync_failures: failures, last_synced_at: six_hours_ago,
        })
        .await?;
    }
    // An errored connection whose consent ran out can only be reconnected.
    create!(BankingConnection::factory().error() {
        user_id: user.id, consecutive_sync_failures: 1, valid_until: Some(hours_ago(24)),
    })
    .await?;

    sweep(&app, false).await;

    let mut expected = vec![active.id, errored.id];
    expected.sort();
    assert_eq!(queued_ids(&queue), expected);

    Ok(())
}

#[laravel::test]
async fn the_sweep_queues_an_active_connection_whose_consent_ran_out_so_it_expires(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = onboarded().await?;
    let lapsed = create!(BankingConnection::factory() {
        user_id: user.id,
        status: BankingConnectionStatus::Active,
        valid_until: Some(laravel::now().timestamp() - 1.minute()),
        last_synced_at: Some(laravel::now().timestamp() - 5.minutes()),
    })
    .await?;

    sweep(&app, false).await;

    assert_eq!(queued_ids(&queue), vec![lapsed.id]);

    Ok(())
}

#[laravel::test]
async fn the_sweep_leaves_alone_a_connection_backing_off_or_synced_in_the_last_three_hours(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = onboarded().await?;
    let six_hours_ago = Some(hours_ago(6));
    create!(BankingConnection::factory() {
        user_id: user.id, rate_limited_until: Some(laravel::now().timestamp() + 1.hour()), last_synced_at: six_hours_ago,
    })
    .await?;
    let backed_off = create!(BankingConnection::factory() {
        user_id: user.id, rate_limited_until: Some(laravel::now().timestamp() - 1.minute()), last_synced_at: six_hours_ago,
    })
    .await?;
    let never_synced = create!(BankingConnection::factory() { user_id: user.id, last_synced_at: None }).await?;
    for minutes_ago in [1, 3 * 60 - 1] {
        create!(BankingConnection::factory() {
            user_id: user.id, last_synced_at: Some(laravel::now().timestamp() - minutes_ago.minutes()),
        })
        .await?;
    }

    sweep(&app, false).await;

    let mut expected = vec![backed_off.id, never_synced.id];
    expected.sort();
    assert_eq!(queued_ids(&queue), expected);

    Ok(())
}

#[laravel::test]
async fn a_full_sweep_resyncs_connections_that_just_synced(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = onboarded().await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id, last_synced_at: Some(laravel::now().timestamp() - 1.minute()),
    })
    .await?;

    sweep(&app, true).await;

    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| {
        job.banking_connection.id == connection.id && job.full_sync
    });

    Ok(())
}

#[laravel::test]
async fn banking_sync_without_filters_queues_the_sweep(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();

    app.command("banking:sync")
        .await
        .assert_successful()
        .assert_error_output_contains("Banking sync jobs dispatched for all active connections.");
    app.command("banking:sync --full").await.assert_successful();

    let sweeps: Vec<bool> = queue
        .pushed::<SyncAllBankingConnectionsJob>()
        .iter()
        .map(|job| job.full_sync)
        .collect();
    assert_eq!(sweeps, vec![false, true]);

    Ok(())
}

#[laravel::test]
async fn banking_sync_queues_the_matching_connections_that_can_sync_even_if_they_just_synced(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = create!(User::factory() { email: "test@example.com" }).await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id, last_synced_at: Some(laravel::now().timestamp() - 1.minute()),
    })
    .await?;
    create!(BankingConnection::factory().expired() { user_id: user.id }).await?;
    let sibling = create!(BankingConnection::factory() { user_id: user.id }).await?;
    BankingConnection::factory().create().await?;

    app.command("banking:sync --user test@example.com --full")
        .await
        .assert_successful()
        .assert_error_output_contains("Banking sync jobs dispatched for 2 connection(s).");
    queue.assert_pushed_times::<SyncBankingConnectionJob>(2);
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| {
        job.banking_connection.id == sibling.id && job.full_sync
    });

    // The connections queued above still hold their unique locks, as they would in PHP.
    let later = create!(BankingConnection::factory() { user_id: user.id }).await?;
    app.command(&format!(
        "banking:sync --user test@example.com --connection {}",
        later.id
    ))
    .await
    .assert_successful()
    .assert_error_output_contains("Banking sync jobs dispatched for 1 connection(s).");
    queue
        .assert_pushed_where::<SyncBankingConnectionJob>(|job| job.banking_connection.id == later.id && !job.full_sync);
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| job.banking_connection.id == connection.id);
    queue.assert_not_pushed::<SyncAllBankingConnectionsJob>();

    Ok(())
}

#[laravel::test]
async fn banking_sync_says_when_nothing_matches(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = create!(User::factory() { email: "test@example.com" }).await?;
    create!(BankingConnection::factory().expired() { user_id: user.id }).await?;

    app.command("banking:sync --user nonexistent@example.com")
        .await
        .assert_failed()
        .assert_error_output_contains("User with email 'nonexistent@example.com' not found.");
    app.command("banking:sync --user test@example.com")
        .await
        .assert_successful()
        .assert_error_output_contains("No active banking connections found matching the given filters.");
    queue.assert_not_pushed::<SyncBankingConnectionJob>();

    Ok(())
}

#[laravel::test]
async fn a_second_sweep_right_after_the_first_queues_nothing_new(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = onboarded().await?;
    let mut connection =
        create!(BankingConnection::factory() { user_id: user.id, last_synced_at: Some(hours_ago(6)) }).await?;

    sweep(&app, false).await;
    // The first sweep's sync succeeds before a redelivered sweep runs.
    update!(connection {
        last_synced_at: Some(laravel::now().timestamp())
    })
    .await?;
    app.travel(15.minutes());
    sweep(&app, false).await;

    queue.assert_pushed_times::<SyncBankingConnectionJob>(1);

    Ok(())
}

fn app_with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

/// Enable Banking answering every request with an authorized session holding no accounts.
fn a_bank_with_nothing_new() -> http::HttpFake {
    http::fake().with(
        "*",
        http::response().json(json!({ "status": "AUTHORIZED", "accounts": [] })),
    )
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_sync_the_sweep_queues_is_logged_as_scheduled(app: Application) -> laravel::Result<()> {
    let _bank = a_bank_with_nothing_new();
    let queue = queue::fake();
    let user = onboarded().await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id, last_synced_at: Some(hours_ago(24)), consecutive_sync_failures: 0,
    })
    .await?;

    sweep(&app, false).await;
    let queued = queue.pushed::<SyncBankingConnectionJob>();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].trigger, BankingSyncTrigger::Scheduled);
    let job = SyncBankingConnectionJob {
        banking_connection: queued[0].banking_connection.clone(),
        full_sync: queued[0].full_sync,
        trigger: queued[0].trigger,
        psu_headers: None,
    };
    app.job(job).attempt(1).await.assert_succeeded();

    let logs = BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].status, BankingSyncLogStatus::Success);
    assert_eq!(
        logs[0].metadata.as_ref().map(|metadata| metadata["trigger"].clone()),
        Some(json!("scheduled"))
    );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn banking_sync_with_sync_runs_each_matching_connection_in_place(app: Application) -> laravel::Result<()> {
    let _bank = a_bank_with_nothing_new();
    let user = create!(User::factory() { email: "test@example.com" }).await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id, last_synced_at: Some(hours_ago(24)), consecutive_sync_failures: 0,
    })
    .await?;

    app.command(&format!(
        "banking:sync --user=test@example.com --connection={} --sync",
        connection.id
    ))
    .await
    .assert_successful()
    .assert_error_output_contains(&format!("Syncing enablebanking connection {}...", connection.id))
    .assert_error_output_contains(&format!("Finished syncing enablebanking connection {}.", connection.id))
    .assert_error_output_contains("Banking sync jobs synced for 1 connection(s).");

    let logs = BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(
        logs[0].metadata.as_ref().map(|metadata| metadata["trigger"].clone()),
        Some(json!("command"))
    );

    Ok(())
}

/// A second worker taking the sweep over would queue every connection again.
#[laravel::test]
async fn the_sweep_is_never_redelivered_to_a_second_worker() {
    let options = SyncAllBankingConnectionsJob::options();
    // The database queue's `retry_after`.
    let retry_after = Duration::from_secs(900);

    assert_eq!(options.tries, Some(1));
    assert!(
        options
            .timeout
            .is_some_and(|timeout| Duration::from(timeout) < retry_after)
    );
}
