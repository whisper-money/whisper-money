//! Opening the app syncs the user's Enable Banking connections with their PSU headers, which the
//! bank counts as an online fetch. The other providers: `app_open_sync_providers.rs`. The provider is faked.

use std::time::Duration;

use app::enums::{BankingConnectionStatus, BankingProvider, BankingSyncLogStatus, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, BankingConnection, BankingSyncLog, User};
use app::services::banking::psu_headers::PsuHeaders;
use laravel::http::client::{self as http, HttpFake};
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::support;

const PAGE: &str = "/privacy";

fn with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

fn minutes_ago(minutes: i64) -> Timestamp {
    laravel::now().timestamp() - minutes.minutes()
}

async fn user() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

/// A connection of a user of its own, last synced long enough ago to be worth a sync.
async fn stale_connection() -> laravel::Result<(User, BankingConnection)> {
    let user = user().await?;
    let connection =
        create!(BankingConnection::factory() { user_id: user.id, last_synced_at: Some(minutes_ago(180)) }).await?;

    Ok((user, connection))
}

/// The queued syncs, once there are `count`: they are queued in the background of the visit.
async fn queued(queue: &QueueFake, count: usize) -> Vec<BankingConnection> {
    for _ in 0..100 {
        if queue.pushed::<SyncBankingConnectionJob>().len() >= count {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    queue
        .pushed::<SyncBankingConnectionJob>()
        .iter()
        .map(|job| job.banking_connection.clone())
        .collect()
}

fn psu_headers(captured_at: Timestamp) -> PsuHeaders {
    PsuHeaders {
        headers: [("Psu-Ip-Address", "203.0.113.7"), ("Psu-User-Agent", "Firefox")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .into(),
        captured_at,
    }
}

fn online_sync(connection: &BankingConnection, psu_headers: Option<PsuHeaders>) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: if psu_headers.is_some() {
            BankingSyncTrigger::AppOpened
        } else {
            BankingSyncTrigger::Scheduled
        },
        psu_headers,
    }
}

/// The connection's bank, listed once per entry of `required`, with an account that has nothing new.
fn bank(connection: &BankingConnection, required: &[&[&str]]) -> HttpFake {
    bank_answering(http::fake(), connection, required)
}

/// [`bank`], after the answers `first` already gives.
fn bank_answering(first: HttpFake, connection: &BankingConnection, required: &[&[&str]]) -> HttpFake {
    let entries: Vec<_> = required
        .iter()
        .map(|headers| {
            json!({
                "name": connection.aspsp_name,
                "country": connection.aspsp_country,
                "required_psu_headers": headers,
            })
        })
        .collect();

    first
        .with("api.enablebanking.com/aspsps*", json!({ "aspsps": entries }))
        .with("api.enablebanking.com/accounts/*/balances", json!({ "balances": [] }))
        .with(
            "api.enablebanking.com/accounts/*/transactions*",
            json!({ "transactions": [], "continuation_key": null }),
        )
}

async fn with_account(connection: &BankingConnection) -> laravel::Result<()> {
    create!(Account::factory().connected() {
        user_id: connection.user_id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("ext-1".to_owned()),
    })
    .await?;

    Ok(())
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
    assert_eq!(logs.len(), 1);

    Ok(logs.remove(0))
}

#[laravel::test(app = with_enable_banking)]
async fn opening_the_app_queues_one_online_sync_with_the_users_headers(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, connection) = stale_connection().await?;

    let visit = async |visitor: &User| {
        app.get(PAGE)
            .acting_as(visitor)
            .header("accept", "text/html,*/*;q=0.8")
            .header("referer", "https://whisper.money/transactions?search=rent")
            .header("user-agent", "Firefox/130")
            .header("accept-language", "es-ES")
            .await
            .assert_ok();
    };
    visit(&user).await;
    assert_eq!(queued(&queue, 1).await.len(), 1);

    // A second connection, which no lock of the first one's job holds back: only the cooldown does.
    create!(BankingConnection::factory() { user_id: user.id, last_synced_at: Some(minutes_ago(180)) }).await?;
    visit(&user).await;
    let (other, others) = stale_connection().await?;
    visit(&other).await;
    let ids: Vec<_> = queued(&queue, 2).await.iter().map(|queued| queued.id).collect();
    assert_eq!(
        ids,
        [connection.id, others.id],
        "once per user however often they open it"
    );

    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| {
        let headers = &job.psu_headers.as_ref().expect("the user's headers").headers;

        job.banking_connection.id == connection.id
            && job.trigger == BankingSyncTrigger::AppOpened
            && headers["Psu-User-Agent"] == "Firefox/130"
            && headers["Psu-Accept-language"] == "es-ES"
            && headers["Psu-Referer"] == "https://whisper.money/transactions"
            && headers["Psu-Ip-Address"] == "127.0.0.1"
    });

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn what_is_not_an_app_open_or_not_worth_a_sync_is_left_alone(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();

    for (accept, inertia) in [("text/html", true), ("application/json", false), ("*/*", false)] {
        let (visitor, _) = stale_connection().await?;
        let request = app.get(PAGE).acting_as(&visitor).header("accept", accept);
        if inertia {
            request.header("x-inertia", "true").await;
        } else {
            request.await;
        }
    }
    let (visitor, _) = stale_connection().await?;
    app.get("/no-such-page")
        .acting_as(&visitor)
        .header("accept", "text/html")
        .await
        .assert_not_found();

    for (factory, synced) in [
        (BankingConnection::factory(), 5),
        (
            BankingConnection::factory()
                .rate_limited()
                .api_key_provider(BankingProvider::Wise),
            180,
        ),
        (BankingConnection::factory().expired(), 180),
    ] {
        let visitor = user().await?;
        let mut connection = factory.create().await?;
        update!(connection {
            user_id: visitor.id,
            last_synced_at: Some(minutes_ago(synced))
        })
        .await?;
        app.get(PAGE)
            .acting_as(&visitor)
            .header("accept", "text/html")
            .await
            .assert_ok();
    }

    // Last, a connection in a rate-limit backoff, which an online sync does reach: once it is
    // queued, the visits before it have had their turn.
    let visitor = user().await?;
    let parked = create!(BankingConnection::factory().rate_limited() {
        user_id: visitor.id, last_synced_at: Some(minutes_ago(180)),
    })
    .await?;
    app.get(PAGE)
        .acting_as(&visitor)
        .header("accept", "text/html")
        .await
        .assert_ok();

    let queued: Vec<_> = queued(&queue, 1).await.iter().map(|connection| connection.id).collect();
    assert_eq!(queued, [parked.id]);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn only_an_online_sync_sends_the_psu_headers_and_only_on_account_requests(
    app: Application,
) -> laravel::Result<()> {
    for online in [true, false] {
        let (_, connection) = stale_connection().await?;
        with_account(&connection).await?;
        // Listed twice, once per authorisation method: what each entry asks for counts.
        let bank = bank(&connection, &[&["Psu-Ip-Address"], &["psu-user-agent"]]);
        let headers = online.then(|| psu_headers(minutes_ago(1)));

        app.job(online_sync(&connection, headers)).await.assert_succeeded();

        let sent = bank.sent();
        let (accounts, others): (Vec<_>, Vec<_>) =
            sent.iter().partition(|request| request.url().contains("/accounts/"));
        assert_eq!(accounts.len(), 2);
        for request in accounts {
            let expected = online.then_some(("203.0.113.7", "Firefox"));
            let ip = request.header("Psu-Ip-Address");
            assert_eq!(ip.zip(request.header("Psu-User-Agent")), expected, "{}", request.url());
        }
        assert!(others.iter().all(|request| request.header("Psu-Ip-Address").is_none()));
        assert!(fresh(&connection).await?.last_synced_at > Some(minutes_ago(1)));
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn an_online_sync_is_skipped_rather_than_spending_a_background_fetch(app: Application) -> laravel::Result<()> {
    let geolocated: &[&[&str]] = &[&["Psu-Ip-Address", "Psu-Geo-Location"]];
    for (required, captured, metadata) in [
        (
            geolocated,
            1,
            json!({
                "trigger": "app_opened",
                "reason": "psu_headers_unavailable",
                "required_psu_headers": ["Psu-Ip-Address", "Psu-Geo-Location"],
            }),
        ),
        (
            &[],
            1,
            json!({ "trigger": "app_opened", "reason": "psu_headers_unavailable", "required_psu_headers": null }),
        ),
        (
            &[&[]],
            60,
            json!({ "trigger": "app_opened", "reason": "psu_headers_stale" }),
        ),
    ] {
        laravel::cache::flush().await?;
        let (_, connection) = stale_connection().await?;
        with_account(&connection).await?;
        let bank = bank(&connection, required);

        app.job(online_sync(&connection, Some(psu_headers(minutes_ago(captured)))))
            .await
            .assert_succeeded();

        assert!(!bank.sent().iter().any(|request| request.url().contains("/accounts/")));
        let log = only_log(&connection).await?;
        assert_eq!(log.status, BankingSyncLogStatus::Skipped);
        assert_eq!(log.metadata, Some(metadata));
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn an_online_sync_runs_in_a_rate_limit_backoff_and_keeps_it(app: Application) -> laravel::Result<()> {
    let connection = create!(BankingConnection::factory().rate_limited() {
        last_synced_at: Some(minutes_ago(180)),
    })
    .await?;
    let parked_until = fresh(&connection).await?.rate_limited_until;
    assert!(parked_until.is_some());
    let _bank = bank(&connection, &[&[]]);

    app.job(online_sync(&connection, Some(psu_headers(minutes_ago(1)))))
        .await
        .assert_succeeded();

    let synced = fresh(&connection).await?;
    assert_eq!(synced.status, BankingConnectionStatus::Active);
    assert!(synced.last_synced_at > Some(minutes_ago(1)));
    assert_eq!(synced.rate_limited_until, parked_until);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn an_online_failure_is_recorded_without_touching_the_connection(app: Application) -> laravel::Result<()> {
    for (status, body) in [
        (429, json!({ "message": "Too many requests" })),
        (400, json!({ "error": "SOMETHING_NEW" })),
        (503, json!([])),
    ] {
        laravel::cache::flush().await?;
        let connection = create!(BankingConnection::factory().rate_limited() {
            last_synced_at: Some(minutes_ago(180)), consecutive_sync_failures: 2,
        })
        .await?;
        with_account(&connection).await?;
        let before = json!(fresh(&connection).await?);
        let first = http::fake().with(
            "api.enablebanking.com/accounts/*",
            http::response().status(status).json(body),
        );
        let _bank = bank_answering(first, &connection, &[&[]]);
        let job = || online_sync(&connection, Some(psu_headers(minutes_ago(1))));

        app.job(job()).await.assert_succeeded();

        assert_eq!(json!(fresh(&connection).await?), before, "{status}");
        assert_eq!(only_log(&connection).await?.status, BankingSyncLogStatus::Failed);

        job().died(&laravel::Error::msg("the job timed out"), 1).await?;
        assert_eq!(json!(fresh(&connection).await?), before, "{status}: a run that died");
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn an_online_run_the_bank_served_nothing_on_does_not_count_as_a_sync(app: Application) -> laravel::Result<()> {
    let (_, connection) = stale_connection().await?;
    with_account(&connection).await?;
    let first = http::fake().with(
        "api.enablebanking.com/accounts/*/balances",
        http::response().status(400).json(json!({ "error": "ASPSP_ERROR" })),
    );
    let _bank = bank_answering(first, &connection, &[&[]]);

    app.job(online_sync(&connection, Some(psu_headers(minutes_ago(1)))))
        .await
        .assert_succeeded();

    assert_eq!(fresh(&connection).await?.last_synced_at, connection.last_synced_at);
    let log = only_log(&connection).await?;
    assert_eq!(log.metadata.expect("metadata")["served_nothing"], true);

    Ok(())
}
