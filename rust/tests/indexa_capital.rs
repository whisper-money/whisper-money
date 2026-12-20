//! Indexa Capital: its client's failures (`BankingClientTransientErrorTest.php`), syncing an
//! account's daily portfolio values (`IndexaCapitalBalanceSyncTest.php`), and the sync job and
//! `banking:sync --sync` over an Indexa connection. Indexa is faked: no test reaches it.

mod support;

use app::enums::{BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, User};
use app::services::banking::BankingError;
use app::services::banking::indexa_capital::{self, IndexaCapitalClient};
use app::services::currency_api::CurrencyApi;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const PERFORMANCE: &str = "api.indexacapital.com/accounts/IC-001/performance";

fn today() -> Date {
    laravel::now().date()
}

fn days_ago(days: i64) -> Date {
    today() - days.days()
}

async fn indexa_account(currency: &str) -> laravel::Result<Account> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::IndexaCapital) {
        user_id: user.id,
    })
    .await?;

    create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("IC-001".to_owned()),
        currency_code: currency,
    })
    .await
}

async fn sync(account: &Account, is_first_sync: bool) -> laravel::Result<()> {
    indexa_capital::sync_balances(
        account,
        &IndexaCapitalClient::new("test-token"),
        is_first_sync,
        &mut CurrencyApi::default(),
    )
    .await
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await
}

async fn balance(account: &Account, date: Date, amount: i64) -> laravel::Result<AccountBalance> {
    create!(AccountBalance::factory() { account_id: account.id, balance_date: date, balance: amount }).await
}

fn portfolios(entries: Value) -> Value {
    json!({ "portfolios": entries })
}

fn entry(date: Date, total: f64) -> Value {
    json!({ "date": date.to_string(), "total_amount": total })
}

#[laravel::test]
async fn an_indexa_capital_timeout_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _indexa = http::fake().with("*", http::failed_connection());

    let Err(BankingError::Transient(failure)) = IndexaCapitalClient::new("api-token").user().await else {
        panic!("a transient failure");
    };

    assert_eq!(failure.provider.as_deref(), Some("indexacapital"));
    assert!(failure.message.starts_with("Indexa Capital"));

    Ok(())
}

#[laravel::test]
async fn an_indexa_capital_500_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _indexa = http::fake().with("*", http::response().status(500).json(json!({ "error": "oops" })));

    let Err(BankingError::Transient(failure)) = IndexaCapitalClient::new("api-token").user().await else {
        panic!("a transient failure");
    };

    assert_eq!(failure.provider.as_deref(), Some("indexacapital"));
    assert_eq!(failure.status_code, Some(500));
    assert!(failure.message.starts_with("Indexa Capital"));

    Ok(())
}

#[laravel::test]
async fn indexa_capital_auth_and_rate_limit_responses_stay_raw(_app: Application) -> laravel::Result<()> {
    for status in [401, 403, 429] {
        let _indexa = http::fake().with("*", http::response().status(status).json(json!({ "error": "nope" })));

        let result = IndexaCapitalClient::new("api-token").user().await;

        assert!(
            matches!(result, Err(BankingError::Http(_))),
            "a {status} stays a request error"
        );
    }

    Ok(())
}

#[laravel::test]
async fn an_indexa_capital_404_on_performance_still_degrades_to_an_empty_result(
    _app: Application,
) -> laravel::Result<()> {
    let _indexa = http::fake().with(
        "api.indexacapital.com/accounts/*/performance",
        http::response().status(404).json(json!({ "error": "not found" })),
    );

    let performance = IndexaCapitalClient::new("api-token").performance("IC-001").await;

    assert_eq!(performance.ok(), Some(json!([])));

    Ok(())
}

#[laravel::test]
async fn syncs_historical_balances_from_indexa_capital_portfolios(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    let _indexa = http::fake().with(
        PERFORMANCE,
        portfolios(json!([
            entry(today(), 15_234.56),
            entry(days_ago(1), 15_200.0),
            entry(days_ago(2), 15_100.0)
        ])),
    );

    sync(&account, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 3);
    assert_eq!(balances[2].balance, 1_523_456);
    assert_eq!(balances[2].balance_date, today());

    Ok(())
}

#[laravel::test]
async fn syncs_all_available_historical_data(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    let _indexa = http::fake().with(
        PERFORMANCE,
        portfolios(json!([
            entry(today(), 10_000.0),
            entry(today() - 12.months(), 9_000.0),
            entry(today() - 3.years(), 8_000.0),
            entry(today() - 5.years(), 7_000.0),
        ])),
    );

    sync(&account, true).await?;

    assert_eq!(balances_of(&account).await?.len(), 4);

    Ok(())
}

#[laravel::test]
async fn updates_existing_balance_for_same_date(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    balance(&account, today(), 100_000).await?;
    let _indexa = http::fake().with(PERFORMANCE, portfolios(json!([entry(today(), 20_000.0)])));

    sync(&account, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 2_000_000);

    Ok(())
}

#[laravel::test]
async fn returns_empty_performance_when_indexa_capital_responds_404(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    let _indexa = http::fake().with(PERFORMANCE, http::response().status(404).body("<html>not found</html>"));

    sync(&account, true).await?;

    assert!(balances_of(&account).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn handles_missing_portfolios_gracefully(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    let _indexa = http::fake().with(PERFORMANCE, json!({ "plan_expected_return": 0.046 }));

    sync(&account, true).await?;

    assert!(balances_of(&account).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn handles_empty_portfolios_array_gracefully(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    let _indexa = http::fake().with(PERFORMANCE, portfolios(json!([])));

    sync(&account, true).await?;

    assert!(balances_of(&account).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn stores_invested_amount_from_net_amounts_data(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("USD").await?;
    let key = |date: Date| date.to_string().replace('-', "");
    let _indexa = http::fake().with(
        PERFORMANCE,
        json!({
            "portfolios": [
                { "date": today().to_string(), "total_amount": 15_000.0, "instruments_cost": 12_000.0, "cash_amount": 300.0 },
                { "date": days_ago(1).to_string(), "total_amount": 14_500.0, "instruments_cost": 12_000.0, "cash_amount": 300.0 },
            ],
            "net_amounts": { key(today()): 11_000.0, key(days_ago(1)): 10_800.0 },
        }),
    );
    // The account is in the user's currency: nothing to convert.
    User::query()
        .filter(User::id.eq(account.user_id))
        .update()
        .currency_code("USD")
        .await?;

    sync(&account, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 2);
    assert_eq!(balances[1].balance, 1_500_000);
    assert_eq!(balances[1].invested_amount, Some(1_100_000));
    assert_eq!(balances[0].invested_amount, Some(1_080_000));

    Ok(())
}

#[laravel::test]
async fn stores_null_invested_amount_when_net_amounts_is_missing(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("USD").await?;
    let _indexa = http::fake().with(PERFORMANCE, portfolios(json!([entry(today(), 15_000.0)])));

    sync(&account, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 1_500_000);
    assert_eq!(balances[0].invested_amount, None);

    Ok(())
}

#[laravel::test]
async fn falls_back_to_total_amount_minus_return_when_net_amounts_is_missing(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("USD").await?;
    User::query()
        .filter(User::id.eq(account.user_id))
        .update()
        .currency_code("USD")
        .await?;
    let _indexa = http::fake().with(
        PERFORMANCE,
        portfolios(json!([{ "date": today().to_string(), "total_amount": 8_000.0, "return": -500.0 }])),
    );

    sync(&account, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances[0].balance, 800_000);
    assert_eq!(balances[0].invested_amount, Some(850_000));

    Ok(())
}

#[laravel::test]
async fn subsequent_sync_only_processes_entries_since_last_balance_date(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    balance(&account, days_ago(5), 1_400_000).await?;
    balance(&account, days_ago(4), 1_410_000).await?;
    let _indexa = http::fake().with(
        PERFORMANCE,
        portfolios(json!([
            entry(days_ago(10), 13_000.0),
            entry(days_ago(6), 13_900.0),
            entry(days_ago(4), 14_200.0),
            entry(days_ago(3), 14_500.0),
            entry(days_ago(2), 14_800.0),
            entry(today(), 15_000.0),
        ])),
    );

    sync(&account, false).await?;

    let balances = balances_of(&account).await?;
    let on = |date: Date| {
        balances
            .iter()
            .find(|balance| balance.balance_date == date)
            .map(|balance| balance.balance)
    };
    assert_eq!(balances.len(), 5, "the boundary day is updated, not duplicated");
    assert_eq!(on(days_ago(5)), Some(1_400_000), "an older day stays as it was");
    assert_eq!(on(days_ago(4)), Some(1_420_000));
    assert_eq!(on(today()), Some(1_500_000));

    Ok(())
}

#[laravel::test]
async fn full_sync_processes_all_entries_regardless_of_existing_balances(_app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    balance(&account, days_ago(2), 1_400_000).await?;
    let _indexa = http::fake().with(
        PERFORMANCE,
        portfolios(json!([
            entry(days_ago(5), 13_000.0),
            entry(days_ago(2), 14_000.0),
            entry(today(), 15_000.0)
        ])),
    );

    sync(&account, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 3);
    assert_eq!(
        balances
            .iter()
            .find(|balance| balance.balance_date == days_ago(2))
            .map(|balance| balance.balance),
        Some(1_400_000)
    );

    Ok(())
}

#[laravel::test]
async fn indexa_capital_sync_only_syncs_balances_not_transactions(app: Application) -> laravel::Result<()> {
    let account = indexa_account("EUR").await?;
    let mut connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(account.banking_connection_id.expect("a connection")))
        .first()
        .await?
        .expect("the connection");
    connection
        .update()
        .last_synced_at(Some(laravel::now().timestamp() - 24.hours()))
        .await?;
    let indexa = http::fake().with(
        PERFORMANCE,
        portfolios(json!([{ "date": "2026-02-18", "total_amount": 10_000.0, "cash_amount": 0, "instruments_amount": 10_000.0 }])),
    );

    app.job(SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    })
    .await
    .assert_succeeded();

    let synced = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection");
    assert!(
        synced
            .last_synced_at
            .is_some_and(|at: Timestamp| at > laravel::now().timestamp() - 1.minute())
    );
    assert_eq!(balances_of(&account).await?.len(), 1);
    assert!(
        indexa
            .sent()
            .iter()
            .all(|request| request.url().ends_with("/performance")),
        "nothing but the performance is asked for"
    );

    Ok(())
}

#[laravel::test]
async fn banking_sync_with_sync_fails_for_auth_errors_instead_of_reporting_success(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "test@example.com" }).await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::IndexaCapital) {
        user_id: user.id,
        last_synced_at: Some(laravel::now().timestamp() - 24.hours()),
    })
    .await?;
    create!(Account::factory() {
        user_id: user.id,
        bank_id: None,
        currency_code: "EUR",
        banking_connection_id: Some(connection.id),
        external_account_id: Some("IC-001".to_owned()),
    })
    .await?;
    let _indexa = http::fake().with(
        "api.indexacapital.com/*",
        http::response().status(401).json(json!({ "error": "Unauthorized" })),
    );

    let result = app
        .command(&format!(
            "banking:sync --user=test@example.com --connection={} --sync",
            connection.id
        ))
        .await;

    assert_ne!(result.exit_code(), 0, "an auth failure is not reported as a success");
    assert!(!result.error_output().contains("Banking sync jobs synced"));

    Ok(())
}
