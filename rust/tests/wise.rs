//! Wise: connecting it with a token (`WiseControllerTest.php`), its client's failures
//! (`WiseTransientErrorTest.php`), and syncing its wallets' balances and history
//! (`WiseBalanceSyncTest.php`, `WisePaginationTest.php`, `WiseSyncBudgetTest.php`). Wise is faked:
//! no test reaches it.

mod support;

use app::enums::{BankingConnectionStatus, BankingProvider};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, Transaction, User};
use app::services::banking::BankingError;
use app::services::banking::wise::{self, WiseClient};
use laravel::http::client::{self as http, Request};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};

/// The value of a query parameter of a request Wise was sent.
fn query_param(request: &Request, name: &str) -> Option<String> {
    let query = request.url().split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.replace("%20", " "))
    })
}

/// Two profiles, personal and business, each with a two-currency borderless account.
fn fake_wise_api() -> http::HttpFake {
    http::fake().with("*", |request: &Request| -> http::FakeHandler {
        let url = request.url();
        if url.contains("/v1/profiles") {
            return json!([
                { "id": 36_875_276, "type": "personal", "details": [] },
                { "id": 87_413_525, "type": "business", "details": { "name": "Day Zero LLC" } },
            ])
            .into();
        }
        if url.contains("/v2/borderless-accounts") {
            match query_param(request, "profileId").as_deref() {
                Some("36875276") => {
                    return json!([{
                        "id": 44_333_087,
                        "profileId": 36_875_276,
                        "balances": [
                            { "currency": "EUR", "amount": { "value": 19.81 } },
                            { "currency": "USD", "amount": { "value": 0 } },
                        ],
                    }])
                    .into();
                }
                Some("87413525") => {
                    return json!([{
                        "id": 67_770_905,
                        "profileId": 87_413_525,
                        "balances": [
                            { "currency": "EUR", "amount": { "value": 100 } },
                            { "currency": "MXN", "amount": { "value": 50 } },
                        ],
                    }])
                    .into();
                }
                _ => {}
            }
        }

        http::response().status(404).json(json!([])).into()
    })
}

async fn wise_connection(user: &User) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory().api_key_provider(BankingProvider::Wise) { user_id: user.id }).await
}

async fn wallet(
    user: &User,
    connection: &BankingConnection,
    external_id: &str,
    currency: &str,
) -> laravel::Result<Account> {
    create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some(external_id.to_owned()),
        currency_code: currency,
    })
    .await
}

async fn wise_user() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR" }).await
}

fn activity(number: i64) -> Value {
    json!({
        "id": format!("activity-{number}"),
        "type": "CARD_PAYMENT",
        "title": format!("Purchase {number}"),
        "primaryAmount": "<negative>10.00 EUR</negative>",
        "secondaryAmount": "",
        "createdOn": (laravel::now() - number.days()).timestamp().to_string(),
    })
}

async fn wise_connection_of(user: &User) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::user_id.eq(user.id) & BankingConnection::provider.eq(BankingProvider::Wise))
        .first()
        .await?
        .expect("a Wise connection"))
}

#[laravel::test]
async fn connecting_wise_builds_pending_accounts_for_every_profile_using_the_profile_id(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _wise = fake_wise_api();
    let user = User::factory().onboarded().create().await?;

    let response = app
        .post("/open-banking/wise/connect")
        .json(json!({ "api_token": "valid-wise-api-token-12345" }))
        .acting_as(&user)
        .await;

    response.assert_ok();
    let body: Value = response.json();
    assert!(body["redirect_url"].is_string() && body["connection_id"].is_string());
    let connection = wise_connection_of(&user).await?;
    assert_eq!(connection.status, BankingConnectionStatus::AwaitingMapping);
    let uids: Vec<&str> = connection
        .pending_accounts_data
        .as_ref()
        .and_then(Value::as_array)
        .expect("pending accounts")
        .iter()
        .filter_map(|account| account["uid"].as_str())
        .collect();
    // Every profile's wallets, keyed by the profile, never by the borderless account (the old bug).
    assert_eq!(uids, ["36875276:EUR", "36875276:USD", "87413525:EUR", "87413525:MXN"]);
    let accounts = Account::query()
        .filter(Account::banking_connection_id.eq(connection.id))
        .count()
        .await?;
    assert_eq!(
        accounts, 0,
        "the mapping step creates the accounts of an onboarded user"
    );

    Ok(())
}

#[laravel::test]
async fn connecting_wise_during_onboarding_auto_creates_accounts_for_both_profiles(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let _wise = fake_wise_api();
    let user = User::factory().create().await?;

    app.post("/open-banking/wise/connect")
        .json(json!({ "api_token": "valid-wise-api-token-12345" }))
        .acting_as(&user)
        .await
        .assert_ok();

    let connection = wise_connection_of(&user).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    let mut uids: Vec<String> = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::banking_connection_id.eq(connection.id))
        .get()
        .await?
        .into_iter()
        .filter_map(|account| account.external_account_id)
        .collect();
    uids.sort();
    assert_eq!(uids, ["36875276:EUR", "36875276:USD", "87413525:EUR", "87413525:MXN"]);
    assert_eq!(queue.pushed::<SyncBankingConnectionJob>().len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_wise_500_while_paginating_activities_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _wise = http::fake().with(
        "api.wise.com/v1/profiles/*/activities*",
        http::response().status(500).json(json!({ "error": "oops" })),
    );

    let result = WiseClient::new("test-token")
        .activities(
            35_242_290,
            "2025-08-10T00:00:00Z",
            "2026-08-10T23:59:59Z",
            Some("cursor-token"),
        )
        .await;

    assert!(matches!(result, Err(BankingError::Transient(_))));

    Ok(())
}

#[laravel::test]
async fn a_wise_timeout_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _wise = http::fake().with("*", http::failed_connection());

    let result = WiseClient::new("test-token").profiles().await;

    assert!(matches!(result, Err(BankingError::Transient(_))));

    Ok(())
}

#[laravel::test]
async fn wise_auth_and_rate_limit_responses_stay_raw_so_the_sync_job_can_act_on_them(
    _app: Application,
) -> laravel::Result<()> {
    for status in [401, 403, 429] {
        let _wise = http::fake().with(
            "api.wise.com/v1/profiles",
            http::response().status(status).json(json!({ "error": "nope" })),
        );

        let result = WiseClient::new("test-token").profiles().await;

        assert!(
            matches!(result, Err(BankingError::Http(_))),
            "a {status} stays a request error"
        );
    }

    Ok(())
}

#[laravel::test]
async fn an_empty_wise_response_body_still_degrades_to_an_empty_result(_app: Application) -> laravel::Result<()> {
    let _wise = http::fake().with("api.wise.com/v2/borderless-accounts*", "");

    let account = WiseClient::new("test-token").borderless_account(35_242_290).await;

    assert_eq!(account.ok(), Some(json!([])));

    Ok(())
}

#[laravel::test]
async fn syncs_the_wise_wallet_balance_for_the_matching_currency(_app: Application) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    let account = wallet(&user, &connection, "36875276:EUR", "EUR").await?;
    let _wise = http::fake().with(
        "api.wise.com/v2/borderless-accounts*",
        json!([{
            "id": 44_333_087,
            "profileId": 36_875_276,
            "balances": [
                { "currency": "USD", "amount": { "value": 100.00, "currency": "USD" } },
                { "currency": "EUR", "amount": { "value": 19.81, "currency": "EUR" } },
            ],
        }]),
    );

    wise::sync_balance(&account, &WiseClient::new("test-token")).await?;

    let balances = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .get()
        .await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 1981);
    assert_eq!(balances[0].balance_date, laravel::now().date());

    Ok(())
}

#[laravel::test]
async fn updates_the_existing_wise_balance_for_today_instead_of_duplicating(_app: Application) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    let account = wallet(&user, &connection, "36875276:EUR", "EUR").await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: laravel::now().date(),
        balance: 36_688,
    })
    .await?;
    let _wise = http::fake().with(
        "api.wise.com/v2/borderless-accounts*",
        json!([{
            "id": 44_333_087,
            "profileId": 36_875_276,
            "balances": [{ "currency": "EUR", "amount": { "value": 19.81, "currency": "EUR" } }],
        }]),
    );

    wise::sync_balance(&account, &WiseClient::new("test-token")).await?;

    let balances = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .get()
        .await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 1981);

    Ok(())
}

#[laravel::test]
async fn a_wise_account_without_an_external_account_id_is_skipped(_app: Application) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: None::<String>,
        currency_code: "EUR",
    })
    .await?;
    let wise = http::fake();

    wise::sync_balance(&account, &WiseClient::new("test-token")).await?;

    let balances = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .count()
        .await?;
    assert_eq!(balances, 0);
    wise.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn the_walk_pages_through_the_whole_history_instead_of_re_reading_page_one(
    _app: Application,
) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    let account = wallet(&user, &connection, "35242290:EUR", "EUR").await?;
    // Wise hands the cursor back as `cursor` but only reads it as `nextCursor`, so a fake keyed off
    // `nextCursor` tells the two apart: the wrong name looks like a first page that never ends.
    let (first, second) = (activity(1), activity(2));
    let wise = http::fake().with(
        "api.wise.com/v1/profiles/*/activities*",
        move |request: &Request| match query_param(request, "nextCursor").as_deref() {
            None => json!({ "activities": [first], "cursor": "page-2" }),
            Some("page-2") => json!({ "activities": [second], "cursor": null }),
            Some(_) => json!({ "activities": [], "cursor": null }),
        },
    );

    let today = laravel::now().date();
    let created = wise::sync_transactions(
        &account,
        &WiseClient::new("test-token"),
        &(today - 1.year()).to_string(),
        &today.to_string(),
        None,
    )
    .await?;

    assert_eq!(created, 2);
    wise.assert_sent_count(2);
    let mut descriptions: Vec<String> = Transaction::query()
        .filter(Transaction::account_id.eq(account.id))
        .get()
        .await?
        .into_iter()
        .map(|transaction| transaction.description)
        .collect();
    descriptions.sort();
    assert_eq!(descriptions, ["Purchase 1", "Purchase 2"]);

    Ok(())
}

/// A wallet with more history than one run can walk: 40 pages, each moving the clock on by the 20
/// seconds a real request spends, so a broken budget fails on the request count instead of hanging.
fn fake_long_wise_history(app: &Application) -> http::HttpFake {
    app.freeze_second();
    let clock = app.clone();
    http::fake()
        .with(
            "api.wise.com/v2/borderless-accounts*",
            json!([{
                "id": 44_333_087,
                "profileId": 35_242_290,
                "balances": [{ "currency": "EUR", "amount": { "value": 19.81, "currency": "EUR" } }],
            }]),
        )
        .with("api.wise.com/v1/profiles/*/activities*", move |request: &Request| {
            let page: i64 = query_param(request, "nextCursor")
                .and_then(|cursor| cursor.strip_prefix("page-")?.parse().ok())
                .unwrap_or(1);
            clock.travel(20.seconds());
            json!({
                "activities": [activity(page)],
                "cursor": (page < 40).then(|| format!("page-{}", page + 1)),
            })
        })
}

#[laravel::test]
async fn a_history_longer_than_the_budget_stops_short_instead_of_getting_the_job_killed(
    app: Application,
) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    wallet(&user, &connection, "35242290:EUR", "EUR").await?;
    let _wise = fake_long_wise_history(&app);

    let metadata = wise::sync(&connection, true).await?;

    // 20 seconds a page against a 90-second budget: the fifth page closes it.
    assert_eq!(metadata["transactions_synced"], json!(5));
    assert_eq!(metadata["wallets_skipped_on_budget"], json!(0));

    Ok(())
}

#[laravel::test]
async fn the_budget_covers_the_whole_connection_not_each_wallet_separately(app: Application) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    for currency in ["EUR", "USD", "GBP"] {
        wallet(&user, &connection, &format!("35242290:{currency}"), currency).await?;
    }
    let wise = fake_long_wise_history(&app);

    let metadata = wise::sync(&connection, true).await?;

    assert!(metadata["wallets_skipped_on_budget"].as_u64() > Some(0));
    assert!(
        wise.sent().len() < 12,
        "one budget's worth of pages, not one per wallet"
    );

    Ok(())
}

#[laravel::test]
async fn a_wallet_whose_balance_request_fails_still_gets_its_transactions(_app: Application) -> laravel::Result<()> {
    let user = wise_user().await?;
    let connection = wise_connection(&user).await?;
    wallet(&user, &connection, "35242290:EUR", "EUR").await?;
    let _wise = http::fake()
        .with(
            "api.wise.com/v2/borderless-accounts*",
            http::response().status(500).json(json!({ "message": "boom" })),
        )
        .with(
            "api.wise.com/v1/profiles/*/activities*",
            json!({ "activities": [activity(1)], "cursor": null }),
        );

    let metadata = wise::sync(&connection, true).await?;

    // Ordering the balance first must not make it load-bearing.
    assert_eq!(metadata["balances_failed"], json!(1));
    assert_eq!(metadata["transactions_synced"], json!(1));

    Ok(())
}
