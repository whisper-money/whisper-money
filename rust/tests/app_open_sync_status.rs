//! `GET /open-banking/app-open-sync/status`: what the app shows of the round of bank syncs opening it
//! starts. The provider is faked.

use app::config::accounts::Accounts;
use app::enums::{
    AccountType, BankingConnectionActionReason, BankingConnectionStatus, BankingSyncTrigger, TransactionSource,
};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, Space, Transaction, User};
use app::services::banking::app_open_sync::{self, Answer};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{cache, task};
use serde_json::{Value, json};

use crate::support;

const STATUS: &str = "/open-banking/app-open-sync/status";

fn with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

async fn user() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

/// A connection of `user` worth a sync, to a bank of that name, with one account in `currency`.
async fn connection(user: &User, bank: &str, currency: &str) -> laravel::Result<(BankingConnection, Account)> {
    let connection = create!(BankingConnection::factory() {
        user_id: user.id,
        aspsp_name: bank.to_owned(),
        aspsp_logo: Some("https://example.com/logo.png".to_owned()),
        last_synced_at: Some(laravel::now().timestamp() - 180.minutes()),
    })
    .await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        name: format!("{bank} account"),
        r#type: AccountType::Checking,
        currency_code: currency.to_owned(),
        banking_connection_id: Some(connection.id),
        external_account_id: Some(format!("ext-{}", connection.id)),
    })
    .await?;

    Ok((connection, account))
}

async fn with_balance(account: &Account, balance: i64) -> laravel::Result<()> {
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: laravel::now().date().yesterday()?,
        balance: balance,
    })
    .await?;

    Ok(())
}

async fn status(app: &Application, user: &User) -> Value {
    app.get(STATUS)
        .acting_as(user)
        .header("accept", "application/json")
        .header("user-agent", "Firefox/130")
        .await
        .assert_ok()
        .json()
}

/// The syncs the rounds queued, once there are `count`.
async fn queued(queue: &QueueFake, count: usize) -> Vec<SyncBankingConnectionJob> {
    for _ in 0..200 {
        if queue.pushed::<SyncBankingConnectionJob>().len() >= count {
            break;
        }
        task::sleep(10.milliseconds()).await;
    }
    let pushed = queue.pushed::<SyncBankingConnectionJob>();
    assert_eq!(pushed.len(), count);

    pushed
        .iter()
        .map(|job| SyncBankingConnectionJob {
            banking_connection: job.banking_connection.clone(),
            full_sync: job.full_sync,
            trigger: job.trigger,
            psu_headers: job.psu_headers.clone(),
        })
        .collect()
}

fn movement(id: usize, day: &str, amount: &str, currency: &str) -> Value {
    json!({
        "transaction_id": format!("tx-{id}"),
        "status": "BOOK",
        "credit_debit_indicator": "DBIT",
        "transaction_amount": { "amount": amount, "currency": currency },
        "booking_date": day,
        "remittance_information": [format!("Shop {id}")],
    })
}

/// A provider that lists `connection`'s bank and answers for its accounts.
fn bank(
    connection: &BankingConnection,
    balances: http::FakeResponse,
    transactions: http::FakeResponse,
) -> http::HttpFake {
    http::fake()
        .with(
            "api.enablebanking.com/aspsps*",
            json!({ "aspsps": [{
                "name": connection.aspsp_name,
                "country": connection.aspsp_country,
                "required_psu_headers": [],
            }] }),
        )
        .with("api.enablebanking.com/accounts/*/balances", balances)
        .with("api.enablebanking.com/accounts/*/transactions*", transactions)
}

fn balance(amount: &str, currency: &str) -> http::FakeResponse {
    http::response().json(json!({ "balances": [{
        "balance_type": "CLBD",
        "balance_amount": { "amount": amount, "currency": currency },
    }] }))
}

fn transactions(rows: &[Value]) -> http::FakeResponse {
    http::response().json(json!({ "transactions": rows, "continuation_key": null }))
}

fn refusal(status: u16) -> http::FakeResponse {
    http::response()
        .status(status)
        .json(json!({ "error": "SOMETHING_NEW" }))
}

#[laravel::test(app = with_enable_banking)]
async fn the_page_may_ask_before_or_after_its_own_load_starts_the_round(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (connection, account) = connection(&user, "Bank", "EUR").await?;

    // The service worker drew the page from its cache: the request comes before the page load.
    let first = status(&app, &user).await;
    app.get("/privacy")
        .acting_as(&user)
        .header("accept", "text/html")
        .await
        .assert_ok();

    let running = status(&app, &user).await;
    assert_eq!(running, first, "both are the same round");
    assert_eq!(running["state"], "running");
    assert_eq!(running["finished_at"], Value::Null);
    assert_eq!(
        running["banks"],
        json!([{
            "id": connection.id,
            "name": "Bank",
            "logo": "https://example.com/logo.png",
            "state": "waiting",
            "brings_transactions": true,
            "user_action": "reconnect",
            "new_transactions": 0,
            "accounts": [{
                "id": account.id, "name": "Bank account", "currency": "EUR",
                "balance_before": null, "balance_after": null,
            }],
        }])
    );
    assert_eq!(
        running["transactions"],
        json!({ "count": 0, "newest": [], "url": null })
    );
    let jobs = queued(&queue, 1).await;
    assert_eq!(jobs[0].trigger, BankingSyncTrigger::AppOpened);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn there_is_no_round_without_a_bank_to_ask(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let none = json!({
        "state": "none", "id": null, "started_at": null, "finished_at": null, "banks": [], "others": [],
        "result_at": null, "transactions": { "count": 0, "newest": [], "url": null },
    });

    assert_eq!(status(&app, &user().await?).await, none, "no banks");

    // What the cooldown's key held before the rounds were recorded.
    let earlier = user().await?;
    connection(&earlier, "Bank", "EUR").await?;
    cache::put(&format!("banking:app-open-sync:{}", earlier.id), true, 30.minutes()).await?;
    assert_eq!(
        status(&app, &earlier).await["state"],
        "none",
        "a cooldown from before the deploy"
    );
    queue.assert_nothing_pushed();

    app.travel(31.minutes());
    let first = status(&app, &earlier).await;
    assert_eq!(first["state"], "running", "the cooldown is over");

    // Finished or not, the round is the only one until its own cooldown ends.
    connection(&earlier, "Another", "EUR").await?;
    app.travel(29.minutes());
    let still = status(&app, &earlier).await;
    assert_eq!((&still["state"], &still["id"]), (&json!("finished"), &first["id"]));
    app.travel(2.minutes());
    assert_ne!(status(&app, &earlier).await["id"], first["id"]);
    queued(&queue, 3).await;

    Ok(())
}

async fn synced_ago(connection: &mut BankingConnection, minutes: i64) -> laravel::Result<()> {
    update!(connection {
        last_synced_at: Some(laravel::now().timestamp() - minutes.minutes())
    })
    .await
}

#[laravel::test(app = with_enable_banking)]
async fn the_connections_not_asked_come_with_their_last_sync_and_balance(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (mut recent, account) = connection(&user, "Recent", "EUR").await?;
    synced_ago(&mut recent, 12).await?;
    with_balance(&account, 10_000).await?;
    // As stored, in whole seconds.
    let fresh = recent.fresh().await?.expect("the connection");

    let quiet = status(&app, &user).await;
    assert_eq!((&quiet["state"], &quiet["banks"]), (&json!("none"), &json!([])));
    let others = json!([{
        "id": recent.id, "name": "Recent", "logo": "https://example.com/logo.png",
        "updated_at": fresh.last_synced_at,
        "new_transactions": 0,
        "accounts": [{
            "id": account.id, "name": "Recent account", "currency": "EUR",
            "balance_before": null, "balance_after": 10_000,
        }],
    }]);
    assert_eq!(quiet["others"], others);
    queue.assert_nothing_pushed();

    // One more is due: only that one is asked, and the round ends without the other.
    let (due, _) = connection(&user, "Due", "EUR").await?;
    let running = status(&app, &user).await;
    assert_eq!(running["state"], "running");
    assert_eq!(running["banks"].as_array().map(Vec::len), Some(1));
    assert_eq!(running["banks"][0]["id"], json!(due.id));
    assert_eq!(running["others"], others);
    queued(&queue, 1).await;
    app_open_sync::record(&due, &Answer::Served(Vec::new())).await;
    let finished = status(&app, &user).await;
    assert_eq!((&finished["state"], &finished["others"]), (&json!("finished"), &others));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn only_working_connections_that_have_synced_are_shown_without_being_asked(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    // A round is on, so that none of these is asked.
    connection(&user, "Asked", "EUR").await?;
    status(&app, &user).await;

    connection(&user, "Working", "EUR").await?;
    let (mut limited, _) = connection(&user, "Limited", "EUR").await?;
    update!(limited {
        rate_limited_until: Some(laravel::now().timestamp() + 1.hours())
    })
    .await?;
    let (mut unsynced, _) = connection(&user, "Unsynced", "EUR").await?;
    update!(unsynced { last_synced_at: None }).await?;
    let (mut lapsed, _) = connection(&user, "Lapsed", "EUR").await?;
    update!(lapsed {
        valid_until: Some(laravel::now().timestamp() - 1.hours())
    })
    .await?;
    let (mut expired, _) = connection(&user, "Expired", "EUR").await?;
    update!(expired {
        status: BankingConnectionStatus::Expired
    })
    .await?;
    let (mut rejecting, _) = connection(&user, "Rejecting", "EUR").await?;
    update!(rejecting {
        status: BankingConnectionStatus::Error,
        action_required_reason: Some(BankingConnectionActionReason::BankKeepsRejecting),
    })
    .await?;
    let (mut removed, _) = connection(&user, "Removed", "EUR").await?;
    update!(removed {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    let others = status(&app, &user).await["others"].clone();
    let names: Vec<_> = others
        .as_array()
        .into_iter()
        .flatten()
        .map(|bank| bank["name"].as_str())
        .collect();
    assert_eq!(names, [Some("Limited"), Some("Working")]);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_shared_account_is_shown_no_connections(app: Application) -> laravel::Result<()> {
    let accounts = Accounts::current().await?;
    let press = create!(User::factory().onboarded() { email: accounts.press_email.clone() }).await?;
    let (mut recent, _) = connection(&press, "Recent", "EUR").await?;
    synced_ago(&mut recent, 5).await?;

    let answer = status(&app, &press).await;
    assert_eq!((&answer["state"], &answer["others"]), (&json!("none"), &json!([])));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_finished_round_tells_what_each_bank_brought(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (euros, euro_account) = connection(&user, "Alpha", "EUR").await?;
    let (yens, yen_account) = connection(&user, "Beta", "JPY").await?;
    with_balance(&euro_account, 10_000).await?;
    // Neither of these is the round's: one was there, the other the user typed.
    create!(Transaction::factory() {
        user_id: user.id, account_id: euro_account.id, created_at: Some(laravel::now().timestamp() - 1.hours()),
    })
    .await?;

    status(&app, &user).await;
    create!(Transaction::factory() { user_id: user.id, account_id: euro_account.id }).await?;
    let mut jobs = queued(&queue, 2).await;
    jobs.sort_by(|a, b| a.banking_connection.aspsp_name.cmp(&b.banking_connection.aspsp_name));
    let yen_job = jobs.pop().expect("Beta's");
    let euro_job = jobs.pop().expect("Alpha's");

    let today = laravel::now().date();
    let days: Vec<String> = (0..6).map(|days| (today - days.days()).to_string()).collect();
    let rows: Vec<Value> = (0..5).map(|n| movement(n, &days[n + 1], "5.50", "EUR")).collect();
    {
        let _bank = bank(&euros, balance("72.50", "EUR"), transactions(&rows));
        app.job(euro_job).await.assert_succeeded();
    }
    let halfway = status(&app, &user).await;
    assert_eq!(halfway["state"], "running");
    assert_eq!(halfway["banks"][0]["state"], "done");
    assert_eq!(halfway["banks"][1]["state"], "waiting");

    {
        let _bank = bank(
            &yens,
            balance("1500", "JPY"),
            transactions(&[movement(9, &days[0], "300", "JPY")]),
        );
        app.job(yen_job).await.assert_succeeded();
    }
    let finished = status(&app, &user).await;

    assert_eq!(finished["state"], "finished");
    assert!(finished["finished_at"].is_string());
    let [alpha, beta] = finished["banks"].as_array().expect("banks").as_slice() else {
        panic!("two banks");
    };
    assert_eq!(alpha["new_transactions"], 5);
    assert_eq!(alpha["accounts"][0]["balance_before"], 10_000);
    assert_eq!(alpha["accounts"][0]["balance_after"], 7_250);
    assert_eq!(beta["accounts"][0]["balance_before"], Value::Null, "it had none");
    assert_eq!(beta["accounts"][0]["balance_after"], 1500, "yens have no cents");

    let new = &finished["transactions"];
    assert_eq!(new["count"], 6);
    let newest = new["newest"].as_array().expect("transactions");
    let dates: Vec<_> = newest
        .iter()
        .map(|row| row["date"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(dates, days[..4]);
    let first = newest[0].as_object().expect("a transaction");
    assert_eq!(
        (
            &first["account_id"],
            &first["description"],
            &first["amount"],
            &first["currency"]
        ),
        (&json!(yen_account.id), &json!("Shop 9"), &json!(-300), &json!("JPY"))
    );
    let url = new["url"].as_str().expect("a link");
    assert!(
        url.contains(&format!("date_from={}&date_to={}", days[5], days[0])),
        "{url}"
    );
    assert!(url.contains(&euro_account.id.to_string()) && url.contains(&yen_account.id.to_string()));
    app.get(url).acting_as(&user).await.assert_ok();

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn every_outcome_ends_the_bank_in_the_round(app: Application) -> laravel::Result<()> {
    // Late enough in UTC to be the next day already in Madrid.
    app.travel_to("2026-07-14T22:30:00Z".parse::<laravel::time::Timestamp>()?);
    let tomorrow = "2026-07-15";
    let day = laravel::now().date().to_string();
    let quiet = || transactions(&[]);
    for (case, balances, movements, state, after) in [
        ("nothing new", balance("10", "EUR"), quiet(), "done", json!(1_000)),
        (
            "an allowance spent",
            balance("12", "EUR"),
            refusal(429),
            "no_answer",
            Value::Null,
        ),
        (
            "a failure",
            balance("12", "EUR"),
            refusal(400),
            "no_answer",
            Value::Null,
        ),
        ("an outage", refusal(503), refusal(503), "no_answer", Value::Null),
        ("nothing served", refusal(400), quiet(), "no_answer", Value::Null),
        (
            "a balance allowance spent",
            refusal(429),
            quiet(),
            "no_answer",
            Value::Null,
        ),
        (
            "transactions out of reach",
            balance("12", "EUR"),
            http::response()
                .status(400)
                .json(json!({ "error": "ACCOUNT_DOES_NOT_EXIST" })),
            "no_answer",
            Value::Null,
        ),
        (
            "an empty balance list",
            http::response().json(json!({ "balances": [] })),
            quiet(),
            "done",
            Value::Null,
        ),
        (
            "a balance the bank dates tomorrow",
            http::response().json(json!({ "balances": [{
                "balance_type": "CLBD",
                "reference_date": tomorrow,
                "balance_amount": { "amount": "12", "currency": "EUR" },
            }] })),
            quiet(),
            "done",
            json!(1_200),
        ),
        (
            "no balance served",
            refusal(400),
            transactions(&[movement(1, &day, "1", "EUR")]),
            "done",
            Value::Null,
        ),
    ] {
        let user = user().await?;
        let (connection, account) = connection(&user, "Bank", "EUR").await?;
        with_balance(&account, 1_000).await?;
        let queue = queue::fake();
        status(&app, &user).await;
        let job = queued(&queue, 1).await.remove(0);
        let _bank = bank(&connection, balances, movements);

        app.job(job).await.assert_succeeded();

        let finished = status(&app, &user).await;
        assert_eq!(finished["state"], "finished", "{case}");
        assert_eq!(finished["banks"][0]["state"], state, "{case}");
        assert_eq!(finished["banks"][0]["accounts"][0]["balance_after"], after, "{case}");
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_bank_that_was_not_asked_or_wants_its_user_ends_too(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (mut lapsed, _) = connection(&user, "Lapsed", "EUR").await?;
    update!(lapsed {
        valid_until: Some(laravel::now().timestamp() - 1.hours())
    })
    .await?;
    let (killed, _) = connection(&user, "Killed", "EUR").await?;
    let (mut removed, _) = connection(&user, "Removed", "EUR").await?;
    let (busy, _) = connection(&user, "Busy", "EUR").await?;
    SyncBankingConnectionJob::queue_for(&busy, BankingSyncTrigger::Scheduled).await?;

    let running = status(&app, &user).await;
    assert_eq!(running["banks"].as_array().map(Vec::len), Some(4));
    for job in queued(&queue, 4).await {
        if job.banking_connection.id == lapsed.id {
            app.job(job).await.assert_succeeded();
        } else if job.banking_connection.id == killed.id {
            job.died(&laravel::Error::msg("the worker was killed"), 2).await?;
        }
    }
    update!(removed {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    let finished = status(&app, &user).await;
    assert_eq!(finished["state"], "finished");
    let states: Vec<_> = finished["banks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|bank| (bank["name"].as_str(), bank["state"].as_str()))
        .collect();
    assert_eq!(
        states,
        [
            (Some("Busy"), Some("no_answer")),
            (Some("Killed"), Some("no_answer")),
            (Some("Lapsed"), Some("needs_user")),
        ]
    );

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_round_does_not_wait_past_its_deadline(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    connection(&user, "Bank", "EUR").await?;
    assert_eq!(status(&app, &user).await["state"], "running");

    app.travel(121.seconds());

    let finished = status(&app, &user).await;
    assert_eq!(finished["state"], "finished");
    assert_eq!(finished["banks"][0]["state"], "no_answer");

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn banks_that_finish_at_once_do_not_overwrite_each_other(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    let mut connections = Vec::new();
    for n in 0..8 {
        connections.push(connection(&user, &format!("Bank {n}"), "EUR").await?.0);
    }
    status(&app, &user).await;

    task::map(connections, 8, async |connection| {
        app_open_sync::record(&connection, &Answer::Served(Vec::new())).await;

        Ok::<(), laravel::Error>(())
    })
    .await?;

    let finished = status(&app, &user).await;
    assert_eq!(finished["state"], "finished");
    let banks = finished["banks"].as_array().expect("banks");
    assert_eq!(banks.len(), 8);
    assert!(banks.iter().all(|bank| bank["state"] == "done"));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_scheduled_sync_leaves_the_round_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    let (connection, _) = connection(&user, "Bank", "EUR").await?;
    status(&app, &user).await;
    let _bank = bank(&connection, balance("10", "EUR"), transactions(&[]));

    app.job(SyncBankingConnectionJob {
        banking_connection: connection,
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    })
    .await
    .assert_succeeded();

    assert_eq!(status(&app, &user).await["banks"][0]["state"], "waiting");

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_round_is_only_its_users_even_in_a_shared_space(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, partner) = (user().await?, user().await?);
    let shared = Space::factory().create().await?;
    for member in [&owner, &partner] {
        shared.add_member(member, "member").await?;
    }
    let (mut mine, mut account) = connection(&owner, "Mine", "EUR").await?;
    let (mut theirs, mut their_account) = connection(&partner, "Theirs", "EUR").await?;
    for (connection, account) in [(&mut mine, &mut account), (&mut theirs, &mut their_account)] {
        update!(connection {
            space_id: Some(shared.id)
        })
        .await?;
        update!(account {
            space_id: Some(shared.id)
        })
        .await?;
    }

    let of_owner = status(&app, &owner).await;
    let of_partner = status(&app, &partner).await;
    app_open_sync::record(&mine, &Answer::Served(Vec::new())).await;

    let ids = |status: &Value| -> Vec<Uuid> {
        let banks = status["banks"].as_array().into_iter().flatten();
        banks.filter_map(|bank| bank["id"].as_str()?.parse().ok()).collect()
    };
    assert_eq!(ids(&of_owner), [mine.id]);
    assert_eq!(ids(&of_partner), [theirs.id]);
    assert_eq!(status(&app, &owner).await["state"], "finished");
    assert_eq!(status(&app, &partner).await["state"], "running");
    let of_stranger = status(&app, &user().await?).await;
    assert_eq!(
        (&of_stranger["banks"], &of_stranger["others"]),
        (&json!([]), &json!([]))
    );
    app.get(STATUS)
        .header("accept", "application/json")
        .await
        .assert_status(401);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_round_that_can_not_be_recorded_does_not_fail_the_sync(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (connection, _) = connection(&user, "Bank", "EUR").await?;
    status(&app, &user).await;
    let job = queued(&queue, 1).await.remove(0);
    let _bank = bank(&connection, balance("10", "EUR"), transactions(&[]));
    support::fail_queries(|sql| sql.contains("AS latest ON"));

    app.job(job).await.assert_succeeded();

    let finished = status(&app, &user).await;
    assert_eq!(finished["state"], "finished");
    assert_eq!(finished["banks"][0]["state"], "no_answer");
    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first_or_fail()
        .await?;
    assert!(connection.last_synced_at > Some(laravel::now().timestamp() - 1.minutes()));

    Ok(())
}

fn scheduled(connection: &BankingConnection) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    }
}

/// Runs `job` against a bank with that balance in euros and `count` movements of its own, today's.
async fn sync(app: &Application, job: SyncBankingConnectionJob, amount: &str, count: usize) {
    let day = laravel::now().date().to_string();
    let first = usize::try_from(laravel::now().timestamp().as_second()).unwrap_or_default() * 10;
    let rows: Vec<Value> = (first..first + count).map(|n| movement(n, &day, "1", "EUR")).collect();
    let _bank = bank(&job.banking_connection, balance(amount, "EUR"), transactions(&rows));

    app.job(job).await.assert_succeeded();
}

/// [`status`], for a device that has seen the results up to that time.
async fn status_seen(app: &Application, user: &User, seen_until: &Value) -> Value {
    let seen_until = seen_until.as_str().expect("a time");

    app.get(format!("{STATUS}?seen_until={seen_until}"))
        .acting_as(user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .json()
}

/// What an answer says of its connection of that name, asked or not: new transactions, and balances
/// before and after.
fn change(status: &Value, name: &str) -> Value {
    let bank = [&status["banks"], &status["others"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .find(|bank| bank["name"] == name)
        .expect("the connection");
    let account = &bank["accounts"][0];

    json!([
        bank["new_transactions"],
        account["balance_before"],
        account["balance_after"]
    ])
}

#[laravel::test(app = with_enable_banking)]
async fn what_a_scheduled_sync_brought_is_shown_until_seen(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (alpha, account) = connection(&user, "Alpha", "EUR").await?;
    let (beta, beta_account) = connection(&user, "Beta", "EUR").await?;
    with_balance(&account, 10_000).await?;
    with_balance(&beta_account, 5_000).await?;

    sync(&app, scheduled(&alpha), "98", 2).await;
    sync(&app, scheduled(&beta), "50", 0).await;
    app.travel(12.minutes());

    let news = status(&app, &user).await;
    queued(&queue, 0).await;
    assert_eq!((&news["state"], &news["finished_at"]), (&json!("none"), &Value::Null));
    assert_eq!(change(&news, "Alpha"), json!([2, 10_000, 9_800]));
    assert_eq!(change(&news, "Beta"), json!([0, 5_000, 5_000]));
    assert_eq!(news["transactions"]["count"], 2);
    assert_eq!(news["transactions"]["newest"].as_array().map(Vec::len), Some(2));
    let url = news["transactions"]["url"].as_str().expect("a link");
    assert!(
        url.contains(&account.id.to_string()) && !url.contains(&beta_account.id.to_string()),
        "{url}"
    );

    // Once seen it is still there to look at, as the result of a round.
    let seen = status_seen(&app, &user, &news["result_at"]).await;
    assert_eq!(seen, news);

    // Newer news doesn't bring back the seen one.
    sync(&app, scheduled(&beta), "49", 1).await;
    let newer = status_seen(&app, &user, &news["result_at"]).await;
    assert!(newer["result_at"].as_str() > news["result_at"].as_str());
    assert_eq!(newer["transactions"]["count"], 1);
    assert_eq!(change(&newer, "Alpha"), json!([0, 10_000, 9_800]));
    assert_eq!(status(&app, &user).await["transactions"]["count"], 3);
    // Not a time: as nothing.
    assert_eq!(
        status_seen(&app, &user, &json!("never")).await["transactions"]["count"],
        3
    );

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_scheduled_sync_without_news_leaves_nothing_to_see(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    let (mut bank, mut account) = connection(&user, "Bank", "EUR").await?;
    with_balance(&account, 1_000).await?;
    sync(&app, scheduled(&bank), "12", 0).await;

    let quiet = status(&app, &user).await;
    assert_eq!(change(&quiet, "Bank"), json!([0, 1_000, 1_200]));
    assert_eq!((&quiet["state"], &quiet["result_at"]), (&json!("none"), &Value::Null));
    assert_eq!(quiet["transactions"]["count"], 0);

    // A balance the user corrects is not what the sync changed.
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .update()
        .balance(1_300)
        .await?;
    assert_eq!(
        change(&status(&app, &user).await, "Bank"),
        json!([0, Value::Null, 1_300])
    );
    update!(account {
        banking_connection_id: None
    })
    .await?;
    update!(bank {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    assert_eq!(status(&app, &user).await["others"], json!([]));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_partial_round_counts_the_news_of_the_banks_it_did_not_ask(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (recent, _) = connection(&user, "Recent", "EUR").await?;
    sync(&app, scheduled(&recent), "10", 2).await;
    app.travel(5.minutes());
    let before = status(&app, &user).await;
    connection(&user, "Due", "EUR").await?;

    let running = status(&app, &user).await;
    assert_eq!(
        (&running["state"], &running["result_at"]),
        (&json!("running"), &Value::Null)
    );
    assert_eq!(running["banks"].as_array().map(Vec::len), Some(1));
    assert_eq!(change(&running, "Recent")[0], 2);
    assert_eq!(running["transactions"]["count"], 0);
    sync(&app, queued(&queue, 1).await.remove(0), "20", 1).await;

    let finished = status(&app, &user).await;
    assert_eq!(finished["state"], "finished");
    assert_eq!(finished["result_at"], finished["finished_at"]);
    assert_eq!(finished["transactions"]["count"], 3);
    assert_eq!(change(&finished, "Recent")[0], 2);
    let unseen = status_seen(&app, &user, &before["result_at"]).await;
    assert_eq!(unseen["transactions"]["count"], 1, "only what the round brought");

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn only_the_last_sync_is_told_and_only_if_it_was_a_scheduled_update(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    let untold = json!([0, Value::Null, 900]);

    let (replaced, _) = connection(&user, "Replaced", "EUR").await?;
    sync(&app, scheduled(&replaced), "10", 2).await;
    app.travel(1.minutes());
    let manual = SyncBankingConnectionJob {
        trigger: BankingSyncTrigger::Manual,
        ..scheduled(&replaced)
    };
    sync(&app, manual, "9", 1).await;
    assert_eq!(change(&status(&app, &user).await, "Replaced"), untold);

    let (mut first, _) = connection(&user, "First", "EUR").await?;
    update!(first { last_synced_at: None }).await?;
    sync(&app, scheduled(&first), "9", 3).await;
    assert_eq!(change(&status(&app, &user).await, "First"), untold);

    let (full, _) = connection(&user, "Full", "EUR").await?;
    let import = SyncBankingConnectionJob {
        full_sync: true,
        ..scheduled(&full)
    };
    sync(&app, import, "9", 3).await;
    assert_eq!(change(&status(&app, &user).await, "Full"), untold);

    // Superseded: the connection isn't left synced by it.
    let (superseded, _) = connection(&user, "Superseded", "EUR").await?;
    app_open_sync::start_scheduled(&superseded, laravel::now().timestamp()).await;
    app_open_sync::record_scheduled(&superseded, &Answer::Served(Vec::new())).await;
    assert!(!cache::has(&format!("banking:scheduled-sync:result:{}", superseded.id)).await?);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_failed_scheduled_sync_keeps_what_the_last_one_brought(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    let (connection, account) = connection(&user, "Bank", "EUR").await?;
    with_balance(&account, 1_000).await?;
    sync(&app, scheduled(&connection), "12", 2).await;
    app.travel(5.minutes());

    let _bank = bank(&connection, refusal(503), refusal(503));
    let synced = connection.fresh().await?.expect("the connection");
    app.job(scheduled(&synced)).await;

    assert_eq!(change(&status(&app, &user).await, "Bank"), json!([2, 1_000, 1_200]));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_scheduled_result_that_can_not_be_recorded_does_not_fail_the_sync(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    let (connection, _) = connection(&user, "Bank", "EUR").await?;
    {
        support::fail_queries(|sql| sql.contains("AS latest ON"));
        sync(&app, scheduled(&connection), "12", 2).await;
    }

    let synced = connection.fresh().await?.expect("the connection");
    assert!(synced.last_synced_at > connection.last_synced_at);
    assert!(!cache::has(&format!("banking:scheduled-sync:result:{}", connection.id)).await?);

    Ok(())
}

/// A round at 18:50, a scheduled sync at 19:00 and the app opened again at 19:12.
#[laravel::test(app = with_enable_banking)]
async fn a_finished_round_shows_the_scheduled_sync_that_came_after(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (alpha, account) = connection(&user, "Alpha", "EUR").await?;
    let (beta, _) = connection(&user, "Beta", "EUR").await?;
    with_balance(&account, 10_000).await?;
    status(&app, &user).await;
    for job in queued(&queue, 2).await {
        sync(&app, job, "90", 3).await;
    }
    let round = status(&app, &user).await;
    assert_eq!(round["transactions"]["count"], 6);

    app.travel(10.minutes());
    sync(&app, scheduled(&alpha.fresh().await?.expect("Alpha")), "88", 2).await;
    app.travel(12.minutes());

    let reopened = status(&app, &user).await;
    assert_eq!(
        (&reopened["state"], &reopened["id"]),
        (&json!("finished"), &round["id"])
    );
    assert_eq!(change(&reopened, "Alpha"), json!([2, 9_000, 8_800]));
    assert_eq!(change(&reopened, "Beta")[0], 3);
    assert_eq!(reopened["transactions"]["count"], 5);
    assert!(reopened["finished_at"].as_str() > round["finished_at"].as_str());
    let unseen = status_seen(&app, &user, &round["result_at"]).await;
    assert_eq!(unseen["transactions"]["count"], 2);

    // One more without news leaves nothing new to see.
    let beta = beta.fresh().await?.expect("Beta");
    sync(&app, scheduled(&beta), "90", 0).await;
    let quiet = status(&app, &user).await;
    assert_eq!(quiet["result_at"], reopened["result_at"]);
    assert_eq!(change(&quiet, "Beta")[0], 0);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_retry_tells_what_the_first_attempt_wrote_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = user().await?;
    // The first attempt of one was a worker's from before this was recorded.
    for (name, is_started, expected) in [
        ("Started", true, json!([2, 1_000, 1_200])),
        ("Older", false, json!([0, Value::Null, 1_200])),
    ] {
        let (connection, account) = connection(&user, name, "EUR").await?;
        with_balance(&account, 1_000).await?;
        if is_started {
            app_open_sync::start_scheduled(&connection, laravel::now().timestamp()).await;
        }
        create!(Transaction::factory() {
            user_id: user.id, account_id: account.id, source: TransactionSource::EnableBanking,
        })
        .await?;
        create!(AccountBalance::factory() {
            account_id: account.id, balance_date: laravel::now().date(), balance: 1_100,
        })
        .await?;
        app.travel(30.seconds());

        let day = laravel::now().date().to_string();
        let _bank = bank(
            &connection,
            balance("12", "EUR"),
            transactions(&[movement(1, &day, "1", "EUR")]),
        );
        app.job(scheduled(&connection)).attempt(2).await.assert_succeeded();

        assert_eq!(change(&status(&app, &user).await, name), expected, "{name}");
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_bank_that_gives_a_round_nothing_keeps_the_news_of_its_last_sync(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    let (connection, _) = connection(&user, "Bank", "EUR").await?;
    sync(&app, scheduled(&connection), "10", 2).await;
    app.travel(20.minutes());
    status(&app, &user).await;
    {
        let _bank = bank(&connection, refusal(503), refusal(503));
        app.job(queued(&queue, 1).await.remove(0)).await.assert_succeeded();
    }

    let finished = status(&app, &user).await;
    assert_eq!(finished["banks"][0]["state"], "no_answer");
    assert_eq!(finished["banks"][0]["new_transactions"], 2);
    assert_eq!(finished["transactions"]["count"], 2);

    cache::put(
        &format!("banking:scheduled-sync:result:{}", connection.id),
        json!({ "from": "another version" }),
        1.hours(),
    )
    .await?;
    assert_eq!(status(&app, &user).await["transactions"]["count"], 0);

    Ok(())
}
