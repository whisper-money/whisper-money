//! Syncing bank connections (`SyncRetryAndLoggingTest.php`, `SyncBankingConnectionJobTest.php`): a
//! job dying outside `handle`, and the daily digest of synced transactions. How one run of the job
//! syncs, fails and backs off is `banking_sync_job_parity.rs`'s, against PHP. No test reaches a
//! provider.

use app::enums::{BankingConnectionActionReason, BankingConnectionStatus, BankingSyncLogStatus, BankingSyncTrigger};
use app::jobs::banking::{SendDailyBankTransactionsSyncedEmailJob, SyncBankingConnectionJob};
use app::mail::banking::{BankTransactionsSyncedEmail, BankingConnectionActionRequiredEmail};
use app::models::{Account, Bank, BankingConnection, BankingSyncLog, Transaction, User, UserMailLog, UserSetting};
use app::services::forecast::recurring;
use app::support::php_cache::PhpValues;
use laravel::http::client as http;
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::support;

async fn onboarded() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

fn hours_ago(hours: i64) -> Timestamp {
    laravel::now().timestamp() - hours.hours()
}

#[laravel::test]
async fn a_job_killed_from_outside_errors_the_connection_without_spending_a_retry(
    _app: Application,
) -> laravel::Result<()> {
    let user = onboarded().await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id, consecutive_sync_failures: 0 }).await?;

    killed(&connection)
        .died(&laravel::Error::msg("the job timed out"), 1)
        .await?;

    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Error);
    assert!(connection.error_message.is_some());
    assert_eq!(connection.consecutive_sync_failures, 0);
    let log = only_log(&connection).await?;
    assert_eq!(log.status, BankingSyncLogStatus::Failed);
    assert_eq!(
        log.metadata.expect("metadata")["reason"],
        json!("job_died_outside_handle")
    );

    Ok(())
}

#[laravel::test]
async fn a_second_death_of_an_errored_connection_only_adds_to_its_history(_app: Application) -> laravel::Result<()> {
    let user = onboarded().await?;
    let connection = create!(BankingConnection::factory().error() {
        user_id: user.id, consecutive_sync_failures: 2, error_message: Some("Earlier failure kept.".to_owned()),
    })
    .await?;

    killed(&connection)
        .died(&laravel::Error::msg("the job timed out"), 1)
        .await?;

    let connection = fresh(&connection).await?;
    assert_eq!(connection.consecutive_sync_failures, 2);
    assert_eq!(connection.error_message.as_deref(), Some("Earlier failure kept."));
    assert_eq!(
        only_log(&connection).await?.metadata.expect("metadata")["reason"],
        json!("job_died_outside_handle")
    );

    Ok(())
}

/// A user with bank movements imported ten minutes ago in `banks`' accounts, one per entry.
async fn user_with_synced(timezone: Option<&str>, banks: &[(&str, usize)]) -> laravel::Result<User> {
    let user = create!(User::factory().onboarded() { timezone: timezone.map(str::to_owned) }).await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id, last_synced_at: Some(hours_ago(24)),
    })
    .await?;
    let imported_at = laravel::now().timestamp() - 10.minutes();
    for (name, count) in banks {
        let bank = create!(Bank::factory() { name: *name }).await?;
        let account = create!(Account::factory().connected() {
            user_id: user.id, banking_connection_id: Some(connection.id), bank_id: Some(bank.id),
        })
        .await?;
        for _ in 0..*count {
            create!(Transaction::factory().enable_banking() {
                user_id: user.id, account_id: account.id, created_at: imported_at, updated_at: imported_at,
            })
            .await?;
        }
    }
    Ok(user)
}

fn digest(user: &User) -> SendDailyBankTransactionsSyncedEmailJob {
    let report_date = laravel::now().date().to_string();
    SendDailyBankTransactionsSyncedEmailJob {
        user: user.clone(),
        report_date,
    }
}

#[laravel::test]
async fn the_daily_digest_counts_each_banks_new_transactions_once_a_day(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-04-15T09:00:00Z".parse::<Timestamp>()?);
    let mails = mail::fake();
    let user = user_with_synced(None, &[("Bank B", 1), ("Bank A", 2)]).await?;

    app.job(digest(&user)).await.assert_succeeded();
    app.job(digest(&user)).await.assert_succeeded();

    let sent = mails.queued::<BankTransactionsSyncedEmail>();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].mailable().total_transactions, 3);
    assert_eq!(
        json!(sent[0].mailable().transactions_per_bank),
        json!({ "Bank A": 2, "Bank B": 1 })
    );
    assert_eq!(sent[0].to()[0].email(), user.email);
    assert!(
        UserMailLog::query()
            .filter(UserMailLog::user_id.eq(user.id))
            .filter(UserMailLog::email_identifier.eq("2026-04-15"))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn the_daily_digest_respects_a_user_who_turned_it_off(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-04-15T09:00:00Z".parse::<Timestamp>()?);
    let mails = mail::fake();
    let user = user_with_synced(None, &[("Opted Out Bank", 2)]).await?;
    create!(UserSetting::factory() { user_id: user.id, notify_on_bank_transactions_synced: false }).await?;

    app.job(digest(&user)).await.assert_succeeded();

    mails.assert_nothing_sent();
    assert!(mails.queued::<BankTransactionsSyncedEmail>().is_empty());
    assert_eq!(UserMailLog::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn the_daily_digest_waits_for_eight_in_the_morning_where_the_user_lives(app: Application) -> laravel::Result<()> {
    let mails = mail::fake();
    // PHP's cases, DST change days included.
    for (utc_now, delay) in [
        ("2026-04-15T04:00:00Z", 7200),
        ("2026-10-25T06:00:30Z", 3570),
        ("2026-10-24T21:30:00Z", 34200),
        ("2027-03-28T05:30:00Z", 1800),
        ("2026-04-15T21:30:00Z", 30600),
    ] {
        app.travel_to(utc_now.parse::<Timestamp>()?);
        let user = user_with_synced(Some("Europe/Madrid"), &[("Quiet Hours Bank", 1)]).await?;

        app.job(digest(&user)).await.assert_released_after(delay.seconds());
    }
    assert!(mails.queued::<BankTransactionsSyncedEmail>().is_empty());
    assert_eq!(UserMailLog::query().count().await?, 0);

    // 08:00 in Kathmandu, and a user without a timezone is never held back.
    app.travel_to("2026-04-15T02:15:00Z".parse::<Timestamp>()?);
    for timezone in [Some("Asia/Kathmandu"), None] {
        let user = user_with_synced(timezone, &[("Allowed Hours Bank", 3)]).await?;
        app.job(digest(&user)).await.assert_succeeded();
    }
    assert_eq!(mails.queued::<BankTransactionsSyncedEmail>().len(), 2);

    Ok(())
}

fn killed(connection: &BankingConnection) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    }
}

async fn fresh(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection"))
}

async fn only_log(connection: &BankingConnection) -> laravel::Result<BankingSyncLog> {
    let mut logs = BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .get()
        .await?;
    assert_eq!(logs.len(), 1, "one sync log");
    Ok(logs.remove(0))
}

/// Works out the space's recurring charges (none), which are kept from then on.
async fn keep_charges(user: &User, space_id: Uuid) -> laravel::Result<()> {
    assert!(recurring::kept(user, space_id).await?.is_empty());
    assert!(are_kept(user, space_id).await?);

    Ok(())
}

async fn are_kept(user: &User, space_id: Uuid) -> laravel::Result<bool> {
    let key = format!("forecast:recurring-charges:v2:{}:{space_id}", user.id);

    Ok(PhpValues::database()?.list(&key).await?.is_some())
}

#[laravel::test]
async fn a_sync_that_brings_history_in_bulk_forgets_the_recurring_charges_kept_for_the_connections_space(
    app: Application,
) -> laravel::Result<()> {
    use BankingSyncTrigger::{AccountLinked, AccountMapping, Connect, Manual, Reconnect, Scheduled};
    let _mails = mail::fake();
    let user = onboarded().await?;
    let user = User::find(user.id).await?.expect("the user");
    let space_id = user.current_space_id.expect("a space");

    for (synced_before, full_sync, trigger, forgets) in [
        (false, false, Scheduled, true),
        (true, true, Scheduled, true),
        (true, false, Connect, true),
        (true, false, Reconnect, true),
        (true, false, AccountLinked, true),
        (true, false, AccountMapping, true),
        (true, false, Scheduled, false),
        (true, false, Manual, false),
    ] {
        // Without accounts the sync asks the bank nothing.
        let connection = create!(BankingConnection::factory() {
            user_id: user.id, space_id: Some(space_id), last_synced_at: synced_before.then(|| hours_ago(24)),
        })
        .await?;
        keep_charges(&user, space_id).await?;

        let job = SyncBankingConnectionJob {
            banking_connection: connection,
            full_sync,
            trigger,
        };
        app.job(job).await.assert_succeeded();

        assert_eq!(
            are_kept(&user, space_id).await?,
            !forgets,
            "{trigger:?}, full {full_sync}"
        );
    }

    Ok(())
}

fn with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

async fn synced_account(connection: &BankingConnection, external_id: &str) -> laravel::Result<Account> {
    create!(Account::factory().connected() {
        user_id: connection.user_id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some(external_id.to_owned()),
        currency_code: "EUR",
    })
    .await
}

fn scheduled(connection: &BankingConnection) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    }
}

#[laravel::test(app = with_enable_banking)]
async fn an_account_the_bank_refuses_is_skipped_and_the_rest_of_the_connection_still_syncs(
    app: Application,
) -> laravel::Result<()> {
    let _mails = mail::fake();
    let user = onboarded().await?;

    for (status, refusal) in [
        (
            400,
            json!({ "detail": { "error_name": "AccountNotAccessibleException" } }),
        ),
        (422, json!({ "message": "Wrong transactions period requested" })),
    ] {
        let connection =
            create!(BankingConnection::factory() { user_id: user.id, last_synced_at: hours_ago(24) }).await?;
        synced_account(&connection, "good-account").await?;
        synced_account(&connection, "refused-account").await?;
        let bank = http::fake()
            .with("api.enablebanking.com/accounts/*/balances", json!({ "balances": [] }))
            .with(
                "api.enablebanking.com/accounts/refused-account/transactions*",
                http::response().status(status).json(refusal.clone()),
            )
            .with(
                "api.enablebanking.com/accounts/good-account/transactions*",
                json!({
                    "transactions": [{
                        "transaction_id": format!("tx-{status}"),
                        "status": "BOOK",
                        "booking_date": laravel::now().date().to_string(),
                        "transaction_amount": { "amount": "12.00", "currency": "EUR" },
                        "credit_debit_indicator": "DBIT",
                        "remittance_information": ["Groceries"],
                    }],
                    "continuation_key": null,
                }),
            );

        app.job(scheduled(&connection)).await.assert_succeeded();

        let balances = bank
            .sent()
            .iter()
            .filter(|request| request.url().ends_with("/balances"))
            .count();
        assert_eq!(balances, 2, "{refusal}: the refused account's balance is still read");
        let connection = fresh(&connection).await?;
        assert_eq!(connection.status, BankingConnectionStatus::Active, "{refusal}");
        assert_eq!(connection.error_message, None, "{refusal}");
        let log = only_log(&connection).await?;
        assert_eq!(log.status, BankingSyncLogStatus::Success, "{refusal}");
        assert_eq!(log.metadata.expect("metadata")["transactions_synced"], 1, "{refusal}");
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_manual_retry_the_bank_rejects_again_leaves_the_connection_with_its_owner_without_a_second_email(
    app: Application,
) -> laravel::Result<()> {
    let mails = mail::fake();
    let _queue = queue::fake();
    let user = onboarded().await?;
    let mut connection = create!(BankingConnection::factory().error() {
        user_id: user.id, last_synced_at: hours_ago(72), consecutive_sync_failures: 1,
    })
    .await?;
    update!(connection {
        broken_at: Some(hours_ago(48))
    })
    .await?;
    synced_account(&connection, "ext-1").await?;
    let _bank = http::fake().with(
        "api.enablebanking.com/*",
        http::response().status(400).json(json!({ "error": "ASPSP_ERROR" })),
    );
    let rejected = async |connection: &BankingConnection| {
        app.job(scheduled(connection)).attempt(2).await.assert_failed();
        fresh(connection).await
    };

    let connection = rejected(&connection).await?;
    assert_eq!(mails.queued::<BankingConnectionActionRequiredEmail>().len(), 1);
    app.post(format!("/settings/connections/{}/sync", connection.id))
        .acting_as(&user)
        .await
        .assert_redirect();
    let retried = fresh(&connection).await?;
    assert_eq!(retried.status, BankingConnectionStatus::Active);
    let connection = rejected(&retried).await?;

    assert_eq!(connection.status, BankingConnectionStatus::Error);
    assert_eq!(
        connection.action_required_reason,
        Some(BankingConnectionActionReason::BankKeepsRejecting)
    );
    assert!(connection.requires_user_action());
    assert_eq!(mails.queued::<BankingConnectionActionRequiredEmail>().len(), 1);

    Ok(())
}
