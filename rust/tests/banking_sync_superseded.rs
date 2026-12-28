//! A bank sync that overlaps a reconnect, new credentials or a disconnect: what the user did stands,
//! whatever the older run found, and the sync they asked for isn't lost. The user acts while the run
//! is between two of its calls to the bank ([`meanwhile`]). No test reaches a provider.

use std::cell::RefCell;
use std::pin::Pin;

use app::enums::{
    BankingConnectionActionReason, BankingConnectionStatus, BankingProvider, BankingSyncLogStatus, BankingSyncTrigger,
};
use app::jobs::banking::SyncBankingConnectionJob;
use app::mail::banking::BankingConnectionActionRequiredEmail;
use app::models::{Account, AccountBalance, BankingConnection, BankingSyncLog, User};
use app::services::banking::psu_headers::PsuHeaders;
use laravel::event::Event;
use laravel::http::client::{self as http, HttpFake};
use laravel::mail::{self, MailFake};
use laravel::model::{Created, create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::support;

type Action = Pin<Box<dyn Future<Output = laravel::Result<()>> + Send>>;

thread_local! {
    /// Each test runs on a thread of its own.
    static MEANWHILE: RefCell<Option<Action>> = const { RefCell::new(None) };
}

/// The app, running what [`meanwhile`] holds once a sync stores its first balance.
fn overlapped() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_events(|events, _| {
            events.listen(async |_: Event<Created<AccountBalance>>| -> laravel::Result<()> {
                let action = MEANWHILE.with_borrow_mut(Option::take);
                match action {
                    Some(action) => action.await,
                    None => Ok(()),
                }
            });
        })
        .create()
}

fn meanwhile(action: impl Future<Output = laravel::Result<()>> + Send + 'static) {
    MEANWHILE.set(Some(Box::pin(action)));
}

fn hours_ago(hours: i64) -> Timestamp {
    laravel::now().timestamp() - hours.hours()
}

/// What the bank answers the run's last call with, and how a run nobody overlaps leaves a connection.
struct Outcome {
    name: &'static str,
    failures_before: u8,
    reply: (u16, Value),
    status: BankingConnectionStatus,
    failures: u8,
    reason: Option<BankingConnectionActionReason>,
    logged: BankingSyncLogStatus,
    fails_the_job: bool,
}

fn outcomes() -> Vec<Outcome> {
    use BankingConnectionActionReason::{BankKeepsRejecting, ConsentExpired, SyncKeepsFailing};
    use BankingConnectionStatus::{Active, Error, Expired};
    use BankingSyncLogStatus::{Failed, Skipped, Success};
    let outcome = |name, failures_before, reply, (status, failures, reason), logged, fails_the_job| Outcome {
        name,
        failures_before,
        reply,
        status,
        failures,
        reason,
        logged,
        fails_the_job,
    };
    let nothing_new = json!({ "transactions": [], "continuation_key": null });

    vec![
        outcome("success", 1, (200, nothing_new), (Active, 0, None), Success, false),
        outcome(
            "expired",
            0,
            (401, json!({ "error": "EXPIRED_SESSION" })),
            (Expired, 0, Some(ConsentExpired)),
            Skipped,
            false,
        ),
        outcome(
            "rate limited",
            1,
            (429, json!({ "message": "Too many requests" })),
            (Error, 1, None),
            Failed,
            false,
        ),
        outcome("outage", 1, (503, json!({})), (Error, 1, None), Failed, true),
        outcome(
            "our credentials refused",
            1,
            (403, json!({ "message": "Forbidden" })),
            (Error, 1, None),
            Failed,
            true,
        ),
        outcome(
            "unexpected failure",
            1,
            (400, json!({ "message": "Unsupported request" })),
            (Error, 2, None),
            Failed,
            true,
        ),
        outcome(
            "budget spent",
            2,
            (400, json!({ "message": "Unsupported request" })),
            (Error, 3, Some(SyncKeepsFailing)),
            Failed,
            true,
        ),
        outcome(
            "bank keeps rejecting",
            1,
            (400, json!({ "error": "ASPSP_ERROR" })),
            (Error, 1, Some(BankKeepsRejecting)),
            Failed,
            true,
        ),
    ]
}

/// A connection broken two days ago that the user is renewing (`state-1`), its account `old-1`.
async fn renewing(failures: u8) -> laravel::Result<(User, BankingConnection, Account)> {
    // The token is unique, and a test may go through several of these.
    BankingConnection::query().update().state_token(None::<String>).await?;
    let user = User::factory().onboarded().create().await?;
    let mut connection = create!(BankingConnection::factory().error() {
        user_id: user.id,
        aspsp_name: "Test Bank",
        aspsp_country: "ES",
        session_id: "session-old",
        state_token: Some("state-1".to_owned()),
        last_synced_at: hours_ago(72),
        consecutive_sync_failures: failures,
    })
    .await?;
    update!(connection {
        broken_at: Some(hours_ago(48))
    })
    .await?;
    let account = account_of(&connection, "old-1", "ES111").await?;

    Ok((user, connection, account))
}

async fn account_of(connection: &BankingConnection, uid: &str, iban: &str) -> laravel::Result<Account> {
    create!(Account::factory().connected() {
        user_id: connection.user_id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some(uid.to_owned()),
        iban: Some(iban.to_owned()),
        currency_code: "EUR",
    })
    .await
}

/// A bank that serves everything through the new session, and `reply` for the old one's transactions.
fn bank(reply: &(u16, Value)) -> HttpFake {
    bank_answering(http::fake(), reply)
}

/// [`bank`], after the answers `first` already gives.
fn bank_answering(first: HttpFake, (status, body): &(u16, Value)) -> HttpFake {
    let today = laravel::now().date().to_string();

    first
        .with(
            "api.enablebanking.com/sessions",
            json!({
                "session_id": "session-new",
                "aspsp": { "name": "Test Bank", "country": "ES" },
                "access": { "valid_until": "2099-03-18T10:00:00.000000+00:00" },
                "accounts": [
                    { "uid": "new-1", "account_id": { "iban": "ES111" } },
                    { "uid": "new-2", "account_id": { "iban": "ES222" } },
                ],
            }),
        )
        .with(
            "api.enablebanking.com/sessions/session-new",
            json!({ "status": "AUTHORIZED", "accounts": ["new-1", "new-2"] }),
        )
        .with(
            "api.enablebanking.com/sessions/session-old",
            json!({ "status": "AUTHORIZED", "accounts": ["old-1"] }),
        )
        .with(
            "api.enablebanking.com/accounts/*/balances",
            json!({ "balances": [{
                "balance_type": "ITAV",
                "balance_amount": { "amount": "100.00", "currency": "EUR" },
                "reference_date": today,
            }] }),
        )
        .with(
            "api.enablebanking.com/accounts/old-*/transactions*",
            http::response().status(*status).json(body),
        )
        .with(
            "api.enablebanking.com/accounts/new-*/transactions*",
            json!({ "transactions": [], "continuation_key": null }),
        )
}

/// Takes the connection's place in the queue, and returns the job a worker then runs.
async fn dispatched(connection: &BankingConnection) -> laravel::Result<SyncBankingConnectionJob> {
    SyncBankingConnectionJob::queue_for(connection, BankingSyncTrigger::Scheduled).await?;

    Ok(job(connection, BankingSyncTrigger::Scheduled))
}

fn job(connection: &BankingConnection, trigger: BankingSyncTrigger) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger,
        psu_headers: None,
    }
}

/// The user comes back from the bank with a new session.
async fn reconnects(app: Application, user: User) -> laravel::Result<()> {
    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_session_has("success", "Bank account reconnected successfully.");

    Ok(())
}

async fn fresh(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(connection.fresh().await?.expect("the connection"))
}

async fn uid_of(account: &Account) -> laravel::Result<Option<String>> {
    Ok(account.fresh().await?.expect("the account").external_account_id)
}

/// The sync logs' status, trigger and reason, oldest first.
async fn history(connection: &BankingConnection) -> laravel::Result<Vec<(BankingSyncLogStatus, String, Value)>> {
    Ok(BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .order_by(BankingSyncLog::id)
        .get()
        .await?
        .into_iter()
        .map(|log| {
            let metadata = log.metadata.expect("metadata");
            let trigger = metadata["trigger"].as_str().expect("a trigger").to_owned();
            (log.status, trigger, metadata["reason"].clone())
        })
        .collect())
}

fn triggers(queue: &QueueFake) -> Vec<BankingSyncTrigger> {
    queue
        .pushed::<SyncBankingConnectionJob>()
        .iter()
        .map(|job| job.trigger)
        .collect()
}

fn emails(mails: &MailFake) -> usize {
    mails.queued::<BankingConnectionActionRequiredEmail>().len()
}

fn assert_reconnected(connection: &BankingConnection, context: &str) {
    assert_eq!(connection.status, BankingConnectionStatus::Active, "{context}");
    assert_eq!(connection.session_id.as_deref(), Some("session-new"), "{context}");
    assert_eq!(connection.action_required_reason, None, "{context}");
    assert_eq!(connection.error_message, None, "{context}");
    assert_eq!(connection.consecutive_sync_failures, 0, "{context}");
    assert_eq!(connection.broken_at, None, "{context}");
    assert_eq!(connection.rate_limited_until, None, "{context}");
    assert!(!connection.requires_user_action(), "{context}");
}

#[laravel::test(app = overlapped)]
async fn a_run_nobody_overlaps_leaves_the_connection_as_the_bank_answered(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mails = mail::fake();

    for outcome in outcomes() {
        let name = outcome.name;
        let (_, connection, _) = renewing(outcome.failures_before).await?;
        let _bank = bank(&outcome.reply);
        let (queued, emailed) = (triggers(&queue).len(), emails(&mails));

        let result = app.job(dispatched(&connection).await?).attempt(2).await;

        assert_eq!(result.error().is_some(), outcome.fails_the_job, "{name}");
        let left = fresh(&connection).await?;
        assert_eq!(left.status, outcome.status, "{name}");
        assert_eq!(left.consecutive_sync_failures, outcome.failures, "{name}");
        assert_eq!(left.action_required_reason, outcome.reason, "{name}");
        assert_eq!(left.rate_limited_until.is_some(), name == "rate limited", "{name}");
        assert_eq!(left.broken_at.is_none(), name == "success", "{name}");
        assert_eq!(
            emails(&mails) - emailed,
            usize::from(outcome.reason.is_some()),
            "{name}"
        );
        let history = history(&connection).await?;
        assert_eq!(history.len(), 1, "{name}");
        assert_eq!(history[0].0, outcome.logged, "{name}");
        assert_eq!(
            triggers(&queue).len() - queued,
            1,
            "{name}: only the run itself was queued"
        );
    }

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_reconnect_stands_whatever_the_run_it_overlapped_found(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mails = mail::fake();

    for outcome in outcomes() {
        for attempt in [1, 2] {
            let context = format!("{}, attempt {attempt}", outcome.name);
            let (user, connection, account) = renewing(outcome.failures_before).await?;
            let _bank = bank(&outcome.reply);
            let queued = triggers(&queue).len();
            let run = dispatched(&connection).await?;
            meanwhile(reconnects(app.clone(), user));

            app.job(run).attempt(attempt).await.assert_succeeded();

            assert_reconnected(&fresh(&connection).await?, &context);
            assert_eq!(uid_of(&account).await?.as_deref(), Some("new-1"), "{context}");
            let superseded = (
                BankingSyncLogStatus::Skipped,
                "scheduled".to_owned(),
                json!("superseded"),
            );
            assert_eq!(history(&connection).await?, [superseded], "{context}");
            // The reconnect's own sync, which the run it overlapped had kept out of the queue.
            assert_eq!(
                triggers(&queue)[queued..],
                [BankingSyncTrigger::Scheduled, BankingSyncTrigger::Reconnect]
            );

            app.job(job(&connection, BankingSyncTrigger::Reconnect))
                .await
                .assert_succeeded();

            assert!(
                fresh(&connection).await?.last_synced_at > Some(hours_ago(1)),
                "{context}"
            );
            assert_eq!(history(&connection).await?[1].1, "reconnect", "{context}");
            assert_eq!(triggers(&queue).len() - queued, 2, "{context}: no sync after that one");
        }
    }
    assert_eq!(emails(&mails), 0);

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn an_account_the_reconnect_repointed_is_not_unlinked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _mails = mail::fake();
    let (user, connection, account) = renewing(0).await?;
    // The old session still reads as authorized, for another account.
    let old_session = http::fake().with(
        "api.enablebanking.com/sessions/session-old",
        json!({ "status": "AUTHORIZED", "accounts": ["another"] }),
    );
    let _bank = bank_answering(old_session, &(401, json!({ "error": "CLOSED_SESSION" })));
    let run = dispatched(&connection).await?;
    meanwhile(reconnects(app.clone(), user));

    app.job(run).await.assert_succeeded();

    assert_eq!(uid_of(&account).await?.as_deref(), Some("new-1"));
    assert_reconnected(&fresh(&connection).await?, "unlink");

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_sibling_repointed_at_the_new_session_keeps_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mails = mail::fake();
    let (user, reconnected, _) = renewing(0).await?;
    let sibling = create!(BankingConnection::factory() {
        user_id: user.id,
        aspsp_name: "Test Bank",
        aspsp_country: "ES",
        session_id: "session-old",
        last_synced_at: hours_ago(24),
    })
    .await?;
    let account = account_of(&sibling, "old-2", "ES222").await?;
    let _bank = bank(&(401, json!({ "error": "EXPIRED_SESSION" })));
    let run = dispatched(&sibling).await?;
    meanwhile(reconnects(app.clone(), user));

    app.job(run).await.assert_succeeded();

    assert_reconnected(&fresh(&sibling).await?, "sibling");
    assert_eq!(uid_of(&account).await?.as_deref(), Some("new-2"));
    assert_eq!(emails(&mails), 0);
    let mut synced: Vec<_> = queue
        .pushed::<SyncBankingConnectionJob>()
        .iter()
        .filter(|job| job.trigger == BankingSyncTrigger::Reconnect)
        .map(|job| job.banking_connection.id)
        .collect();
    synced.sort_unstable();
    let mut both = vec![reconnected.id, sibling.id];
    both.sort_unstable();
    assert_eq!(synced, both);

    Ok(())
}

/// An Indexa Capital connection whose second account the provider refuses.
async fn refused_by_indexa() -> laravel::Result<(User, BankingConnection, HttpFake)> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::IndexaCapital) {
        user_id: user.id,
        last_synced_at: hours_ago(24),
    })
    .await?;
    let mut uids = vec!["IC-001", "IC-002"];
    let mut accounts = Vec::new();
    for iban in ["ES111", "ES222"] {
        accounts.push(account_of(&connection, "", iban).await?);
    }
    // The run goes through the accounts by id.
    accounts.sort_by_key(|account| account.id);
    for mut account in accounts {
        update!(account {
            external_account_id: Some(uids.remove(0).to_owned())
        })
        .await?;
    }
    let provider = http::fake()
        .with("api.indexacapital.com/users/me", json!({ "accounts": [] }))
        .with(
            "api.indexacapital.com/accounts/IC-001/performance",
            json!({ "portfolios": [
                { "date": "2026-02-18", "total_amount": 10000.0, "cash_amount": 0, "instruments_amount": 10000.0 },
            ] }),
        )
        .with(
            "api.indexacapital.com/accounts/IC-002/performance",
            http::response().status(403).json(json!({ "message": "Forbidden" })),
        );

    Ok((user, connection, provider))
}

#[laravel::test(app = overlapped)]
async fn a_refused_credential_hands_the_connection_to_the_user(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mails = mail::fake();
    let (_, connection, _provider) = refused_by_indexa().await?;

    app.job(dispatched(&connection).await?).await.assert_failed();

    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Error);
    assert_eq!(connection.consecutive_sync_failures, 4);
    assert_eq!(
        connection.action_required_reason,
        Some(BankingConnectionActionReason::AuthFailed)
    );
    assert_eq!(emails(&mails), 1);

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn new_credentials_stand_whatever_the_old_ones_were_refused(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mails = mail::fake();
    let (user, connection, _provider) = refused_by_indexa().await?;
    let run = dispatched(&connection).await?;
    let (browser, id) = (app.clone(), connection.id);
    meanwhile(async move {
        browser
            .patch(format!("/settings/connections/{id}/credentials"))
            .acting_as(&user)
            .form([("api_token", "new-token-value-12345")])
            .await
            .assert_session_has("success", "Credentials updated. Sync started.");
        Ok(())
    });

    app.job(run).await.assert_succeeded();

    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert_eq!(connection.consecutive_sync_failures, 0);
    assert_eq!(connection.action_required_reason, None);
    assert_eq!(emails(&mails), 0);
    assert_eq!(
        triggers(&queue),
        [BankingSyncTrigger::Scheduled, BankingSyncTrigger::CredentialsUpdated]
    );

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_connection_disconnected_during_a_run_stays_disconnected(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mails = mail::fake();

    for outcome in outcomes() {
        let name = outcome.name;
        let (user, connection, _) = renewing(outcome.failures_before).await?;
        let _bank = bank(&outcome.reply);
        let run = dispatched(&connection).await?;
        let queued = triggers(&queue).len();
        let (browser, id) = (app.clone(), connection.id);
        meanwhile(async move {
            browser
                .delete(format!("/settings/connections/{id}"))
                .acting_as(&user)
                .form([("delete_accounts", "0")])
                .await
                .assert_redirect();
            Ok(())
        });

        app.job(run).attempt(2).await.assert_succeeded();

        let left = fresh(&connection).await?;
        assert_eq!(left.status, BankingConnectionStatus::Revoked, "{name}");
        assert!(left.deleted_at.is_some(), "{name}");
        assert_eq!(triggers(&queue).len(), queued, "{name}");
    }
    assert_eq!(emails(&mails), 0);

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_run_that_died_after_a_reconnect_leaves_it_alone(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, connection, _) = renewing(0).await?;
    let _bank = bank(&(200, json!({})));
    let run = dispatched(&connection).await?;
    reconnects(app.clone(), user).await?;

    run.died(&laravel::Error::msg("the job timed out"), 2).await?;

    assert_reconnected(&fresh(&connection).await?, "died");
    assert_eq!(
        triggers(&queue),
        [BankingSyncTrigger::Scheduled, BankingSyncTrigger::Reconnect]
    );

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_run_that_starts_after_the_reconnect_is_its_sync(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _mails = mail::fake();

    // Queued but not started, or waiting out the backoff of a first attempt that failed.
    for attempt in [1, 2] {
        let (user, connection, _) = renewing(0).await?;
        let _bank = bank(&(400, json!({ "message": "Unsupported request" })));
        let queued = triggers(&queue).len();
        let run = dispatched(&connection).await?;
        if attempt == 2 {
            app.job(job(&connection, BankingSyncTrigger::Scheduled))
                .await
                .assert_failed();
        }
        reconnects(app.clone(), user).await?;

        app.job(run).attempt(attempt).await.assert_succeeded();

        let (status, trigger, _) = history(&connection).await?.pop().expect("a log");
        assert_eq!((status, trigger.as_str()), (BankingSyncLogStatus::Success, "reconnect"));
        assert_eq!(
            triggers(&queue).len() - queued,
            1,
            "attempt {attempt}: one sync is enough"
        );
    }

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_reconnects_sync_that_fails_on_the_new_session_is_not_queued_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, connection, _) = renewing(0).await?;
    let refusal = http::fake().with(
        "api.enablebanking.com/accounts/new-*/transactions*",
        http::response()
            .status(400)
            .json(json!({ "message": "Unsupported request" })),
    );
    let _bank = bank_answering(refusal, &(200, json!({})));
    let run = dispatched(&connection).await?;
    reconnects(app.clone(), user).await?;

    app.job(run).await.assert_failed();
    let last = app
        .job(job(&connection, BankingSyncTrigger::Scheduled))
        .attempt(2)
        .await;
    let error = last.error().expect("a failure");
    job(&connection, BankingSyncTrigger::Scheduled).died(error, 2).await?;

    let left = fresh(&connection).await?;
    assert_eq!(left.status, BankingConnectionStatus::Error);
    assert_eq!(left.consecutive_sync_failures, 1);
    assert_eq!(triggers(&queue), [BankingSyncTrigger::Scheduled]);

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn an_online_run_does_not_stand_in_for_the_reconnects_sync(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _mails = mail::fake();
    let (user, connection, _) = renewing(0).await?;
    let _bank = bank(&(200, json!({ "transactions": [], "continuation_key": null })));
    dispatched(&connection).await?;
    reconnects(app.clone(), user).await?;

    // Its headers are too old to send: it asks the bank nothing.
    app.job(SyncBankingConnectionJob {
        psu_headers: Some(PsuHeaders {
            headers: [("Psu-Ip-Address".to_owned(), "203.0.113.7".to_owned())].into(),
            captured_at: hours_ago(1),
        }),
        ..job(&connection, BankingSyncTrigger::AppOpened)
    })
    .await
    .assert_succeeded();

    assert_eq!(
        triggers(&queue),
        [BankingSyncTrigger::Scheduled, BankingSyncTrigger::Reconnect]
    );

    Ok(())
}

/// The bank revokes the old session while the callback is still exchanging its code for the new one.
#[laravel::test(app = overlapped)]
async fn a_run_that_expires_the_connection_during_the_callback_is_undone_by_it(
    _app: Application,
) -> laravel::Result<()> {
    let (_, mut loaded_by_the_callback, _) = renewing(0).await?;
    update!(loaded_by_the_callback {
        status: BankingConnectionStatus::Active,
        consecutive_sync_failures: 0,
        error_message: None::<String>,
    })
    .await?;
    let mut held_by_the_run = fresh(&loaded_by_the_callback).await?;
    update!(held_by_the_run {
        status: BankingConnectionStatus::Expired,
        action_required_reason: Some(BankingConnectionActionReason::ConsentExpired),
    })
    .await?;

    let session = serde_json::from_value(json!({
        "session_id": "session-new", "access": { "valid_until": "2099-03-18T10:00:00Z" },
    }))?;
    loaded_by_the_callback.activate_with_session(&session, None).await?;

    assert_reconnected(&fresh(&loaded_by_the_callback).await?, "callback");

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_reconnects_sync_that_timed_out_is_not_queued_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _mails = mail::fake();
    let (user, connection, _) = renewing(0).await?;
    let _bank = bank(&(200, json!({})));
    let run = dispatched(&connection).await?;
    reconnects(app.clone(), user).await?;
    // The worker cuts both attempts off while the bank answers.
    meanwhile(async { std::future::pending().await });
    let cut_off = tokio::time::timeout(std::time::Duration::from_millis(300), app.job(run.clone()).attempt(2)).await;
    assert!(cut_off.is_err());

    run.died(&laravel::Error::msg("the job timed out"), 2).await?;

    assert_eq!(fresh(&connection).await?.status, BankingConnectionStatus::Error);
    assert_eq!(triggers(&queue), [BankingSyncTrigger::Scheduled]);

    Ok(())
}

/// The user fixes the key at the provider and saves it as it was, once a run was refused with it.
#[laravel::test(app = overlapped)]
async fn credentials_saved_between_a_refusal_and_the_end_of_its_job_stand(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _mails = mail::fake();
    let (user, connection, _provider) = refused_by_indexa().await?;
    let run = dispatched(&connection).await?;
    app.job(run.clone()).await.assert_failed();
    let token = connection.api_token.as_ref().expect("a token").as_str().to_owned();
    app.patch(format!("/settings/connections/{}/credentials", connection.id))
        .acting_as(&user)
        .form([("api_token", token)])
        .await
        .assert_session_has("success", "Credentials updated. Sync started.");
    assert_eq!(triggers(&queue), [BankingSyncTrigger::Scheduled]);

    run.died(&laravel::Error::msg("Forbidden"), 1).await?;

    let left = fresh(&connection).await?;
    assert_eq!(left.status, BankingConnectionStatus::Active);
    assert_eq!(left.consecutive_sync_failures, 0);
    assert_eq!(
        triggers(&queue),
        [BankingSyncTrigger::Scheduled, BankingSyncTrigger::CredentialsUpdated]
    );

    Ok(())
}

#[laravel::test(app = overlapped)]
async fn a_failed_run_leaves_a_user_at_the_bank_pending(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _mails = mail::fake();
    let (_, connection, _) = renewing(1).await?;
    let _bank = bank(&(400, json!({ "message": "Unsupported request" })));
    let mut starting = fresh(&connection).await?;
    let run = dispatched(&connection).await?;
    meanwhile(async move {
        update!(starting {
            status: BankingConnectionStatus::Pending
        })
        .await?;
        Ok(())
    });

    app.job(run).attempt(2).await.assert_failed();

    let left = fresh(&connection).await?;
    assert_eq!(left.status, BankingConnectionStatus::Pending);
    assert_eq!(left.consecutive_sync_failures, 2);

    Ok(())
}
