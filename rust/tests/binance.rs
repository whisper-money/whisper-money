//! Binance: syncing an account's portfolio value, its past daily balances and its invested amount
//! (`BinanceBalanceSyncTest.php`), the historical job a first sync queues
//! (`SyncBinanceHistoricalBalancesJobTest.php`), and the sync job over a Binance connection.
//! Binance is faked: no test reaches it.

use crate::support::logs::Logs;
use app::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use app::jobs::banking::{SyncBankingConnectionJob, SyncBinanceHistoricalBalancesJob};
use app::models::{Account, AccountBalance, BankingConnection, User};
use app::services::banking::binance::{self, BinanceClient};
use app::services::currency_api::CurrencyApi;
use app::support::sleep;
use laravel::http::client::{self as http, HttpFake};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};
use tracing::Level;

const DEPOSITS: &str = "api.binance.com/sapi/v1/capital/deposit/hisrec*";
const WITHDRAWALS: &str = "api.binance.com/sapi/v1/capital/withdraw/history*";
const SNAPSHOTS: &str = "api.binance.com/sapi/v1/accountSnapshot*";
const ACCOUNT: &str = "api.binance.com/api/v3/account*";
const TICKER: &str = "api.binance.com/api/v3/ticker/price";

async fn binance_account(currency: &str) -> laravel::Result<(BankingConnection, Account)> {
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::Binance) {
        user_id: user.id,
    })
    .await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("binance-portfolio".to_owned()),
        currency_code: currency,
    })
    .await?;

    Ok((connection, account))
}

/// `$service->sync($account, $client, ...)`.
async fn sync(account: &Account, is_first_sync: bool) -> laravel::Result<()> {
    let client = BinanceClient::new("test-key", "test-secret");
    binance::sync_account(account, &client, &mut CurrencyApi::default(), is_first_sync).await
}

/// Binance answering a sync with the given balances and ticker, no history and no snapshots, after
/// whatever `fake` answers first.
fn binance_answering(fake: HttpFake, balances: Value, ticker: Value) -> HttpFake {
    fake.with(DEPOSITS, json!([]))
        .with(WITHDRAWALS, json!([]))
        .with(SNAPSHOTS, json!({ "snapshotVos": [] }))
        .with(ACCOUNT, json!({ "balances": balances }))
        .with(TICKER, ticker)
}

/// A fake that refuses any request no test answers, so none can reach Binance.
fn faked() -> HttpFake {
    http::fake().prevent_stray_requests()
}

/// The rate provider's rates of `target`, on any day.
fn rates(fake: HttpFake, target: &str, rates: Value) -> HttpFake {
    fake.with(&format!("*currencies/{target}*"), json!({ target: rates }))
}

fn holding(asset: &str, free: &str, locked: &str) -> Value {
    json!({ "asset": asset, "free": free, "locked": locked })
}

fn pair(symbol: &str, price: &str) -> Value {
    json!({ "symbol": symbol, "price": price })
}

fn snapshot(days_ago: i64, btc: &str) -> Value {
    let time = laravel::now().timestamp() - (days_ago * 24).hours();
    json!({ "type": "spot", "updateTime": time.as_millisecond(), "data": { "balances": [], "totalAssetOfBtc": btc } })
}

fn record(coin: &str, amount: &str, status: i64, transfer_type: i64, days_ago: i64) -> Value {
    let time = laravel::now().timestamp() - (days_ago * 24).hours();
    json!({ "id": "r", "amount": amount, "coin": coin, "status": status, "transferType": transfer_type, "insertTime": time.as_millisecond() })
}

fn withdrawal(coin: &str, amount: &str, status: i64, days_ago: i64) -> Value {
    let time = laravel::now().date() - days_ago.days();
    json!({ "id": "w", "amount": amount, "coin": coin, "status": status, "transferType": 0, "completeTime": format!("{time} 10:00:00") })
}

/// Pages a history: each push answers one request, then nothing.
fn pages(pages: impl IntoIterator<Item = Value>) -> http::Sequence {
    pages
        .into_iter()
        .fold(http::sequence(), http::Sequence::push)
        .when_empty(json!([]))
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await
}

async fn balance_on(account: &Account, days_ago: i64) -> laravel::Result<AccountBalance> {
    let day = laravel::now().date() - days_ago.days();
    Ok(balances_of(account)
        .await?
        .into_iter()
        .find(|balance| balance.balance_date == day)
        .expect("the day's balance"))
}

#[laravel::test]
async fn syncs_binance_balance_using_direct_eur_pair(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        faked(),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCEUR", "50000.00"), pair("BTCUSDT", "52000.00")]),
    );

    sync(&account, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 5_000_000);
    assert_eq!(balances[0].balance_date, laravel::now().date());

    Ok(())
}

#[laravel::test]
async fn syncs_binance_balance_using_usdt_fallback_conversion(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        faked(),
        json!([holding("SOL", "10.0", "0.0")]),
        json!([pair("SOLUSDT", "100.00"), pair("EURUSDT", "1.10")]),
    );

    sync(&account, false).await?;

    // 10 SOL * 100 USDT / 1.10
    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 90_909);

    Ok(())
}

#[laravel::test]
async fn syncs_binance_balance_for_unsupported_quote_currencies_via_usd_conversion(
    _app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("ARS").await?;
    let _binance = binance_answering(
        rates(faked(), "ars", json!({ "usd": 0.000_714_285_7 })),
        json!([holding("SOL", "10.0", "0.0")]),
        json!([pair("SOLUSDT", "100.00")]),
    );

    sync(&account, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    #[allow(clippy::cast_possible_truncation)]
    let expected = ((1000.0 / 0.000_714_285_7) * 100.0_f64).round() as i64;
    assert_eq!(balances[0].balance, expected);

    Ok(())
}

#[laravel::test]
async fn handles_usd_stablecoins_as_1_1_when_target_is_usd(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("USD").await?;
    let _binance = binance_answering(
        faked(),
        json!([holding("USDT", "500.00", "0.0"), holding("USDC", "300.00", "0.0")]),
        json!([]),
    );

    sync(&account, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 80_000);

    Ok(())
}

#[laravel::test]
async fn includes_locked_balances_in_total(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        faked(),
        json!([holding("BTC", "0.5", "0.5")]),
        json!([pair("BTCEUR", "50000.00")]),
    );

    sync(&account, false).await?;

    assert_eq!(balances_of(&account).await?[0].balance, 5_000_000);

    Ok(())
}

#[laravel::test]
async fn updates_existing_balance_for_same_date(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date(),
        balance: 100_000,
        ..
    })
    .await?;
    let _binance = binance_answering(
        faked(),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCEUR", "60000.00")]),
    );

    sync(&account, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 6_000_000);

    Ok(())
}

#[laravel::test]
async fn handles_empty_balances_gracefully(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let binance = binance_answering(faked(), json!([]), json!([]));

    sync(&account, false).await?;

    assert!(balances_of(&account).await?.is_empty());
    binance.assert_not_sent(|request| request.url().contains("ticker"));

    Ok(())
}

#[laravel::test]
async fn first_sync_fetches_historical_snapshots_and_converts_using_currency_api(
    _app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let snapshots = json!({ "snapshotVos": [snapshot(2, "2.0"), snapshot(1, "2.0")] });
    let _binance = binance_answering(
        rates(faked().with(SNAPSHOTS, snapshots), "eur", json!({ "btc": 0.000_019 })),
        json!([holding("BTC", "2.0", "0.0")]),
        json!([pair("BTCUSDT", "56100.00"), pair("EURUSDT", "1.10")]),
    );

    sync(&account, true).await?;

    assert_eq!(balances_of(&account).await?.len(), 3);
    // 2 BTC / 0.000019
    assert_eq!(balance_on(&account, 2).await?.balance, 10_526_316);
    assert_eq!(balance_on(&account, 1).await?.balance, 10_526_316);
    // 2 BTC * 56100 USDT / 1.10
    assert_eq!(balance_on(&account, 0).await?.balance, 10_200_000);

    Ok(())
}

#[laravel::test]
async fn subsequent_sync_only_fetches_snapshots_since_last_balance_date(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date() - 2.days(),
        balance: 5_000_000,
        ..
    })
    .await?;
    let snapshots = json!({ "snapshotVos": [snapshot(1, "1.0")] });
    let binance = binance_answering(
        rates(faked().with(SNAPSHOTS, snapshots), "eur", json!({ "btc": 0.000_018 })),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCUSDT", "61600.00"), pair("EURUSDT", "1.10")]),
    );

    sync(&account, false).await?;

    assert_eq!(balances_of(&account).await?.len(), 3);
    assert_eq!(balance_on(&account, 1).await?.balance, 5_555_556);
    assert_eq!(balance_on(&account, 0).await?.balance, 5_600_000);
    // One window, from the day after the last balance.
    let asked: Vec<_> = binance
        .sent()
        .into_iter()
        .filter(|request| request.url().contains("accountSnapshot"))
        .collect();
    assert_eq!(asked.len(), 1);
    let yesterday = (laravel::now().date() - 1.days())
        .to_datetime(laravel::time::civil::time(0, 0, 0, 0))
        .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)?
        .timestamp()
        .as_millisecond();
    assert!(asked[0].url().contains(&format!("startTime={yesterday}&")));

    Ok(())
}

#[laravel::test]
async fn historical_sync_values_a_holding_the_rate_provider_cannot_price(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let snapshots = json!({ "snapshotVos": [snapshot(1, "0.02")] });
    let _binance = binance_answering(
        rates(faked().with(SNAPSHOTS, snapshots), "eur", json!({ "btc": 0.000_02 })),
        json!([holding("SOL", "10.0", "0.0")]),
        json!([pair("SOLUSDT", "105.00"), pair("EURUSDT", "1.10")]),
    );

    sync(&account, true).await?;

    // Binance valued the whole account at 0.02 BTC that day: 1000 EUR.
    assert_eq!(balance_on(&account, 1).await?.balance, 100_000);

    Ok(())
}

#[laravel::test]
async fn calculates_invested_amount_from_deposit_and_withdrawal_history(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        rates(
            faked()
                .with(
                    DEPOSITS,
                    pages([json!([
                        record("BTC", "0.5", 1, 0, 30),
                        record("USDT", "1000.00", 1, 0, 20)
                    ])]),
                )
                .with(WITHDRAWALS, pages([json!([withdrawal("USDT", "200.00", 6, 10)])])),
            "eur",
            json!({ "btc": 0.000_02 }),
        ),
        json!([holding("BTC", "0.5", "0.0")]),
        json!([pair("BTCEUR", "50000.00")]),
    );

    sync(&account, true).await?;

    // 0.5 BTC / 0.00002; the dollars find no rate.
    assert_eq!(balances_of(&account).await?[0].invested_amount, Some(2_500_000));

    Ok(())
}

#[laravel::test]
async fn excludes_internal_transfers_from_invested_amount_calculation(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        faked().with(
            DEPOSITS,
            pages([json!([
                record("EUR", "500.00", 1, 0, 30),
                record("EUR", "1000.00", 1, 1, 20)
            ])]),
        ),
        json!([holding("EUR", "500.00", "0.0")]),
        json!([]),
    );

    sync(&account, true).await?;

    assert_eq!(balances_of(&account).await?[0].invested_amount, Some(50_000));

    Ok(())
}

#[laravel::test]
async fn filters_deposits_by_status_1_and_withdrawals_by_status_6(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let mut processing = withdrawal("EUR", "500.00", 4, 5);
    processing["applyTime"] = processing["completeTime"].take();
    let _binance = binance_answering(
        faked()
            .with(
                DEPOSITS,
                pages([json!([
                    record("EUR", "1000.00", 1, 0, 30),
                    record("EUR", "2000.00", 0, 0, 20)
                ])]),
            )
            .with(
                WITHDRAWALS,
                pages([json!([withdrawal("EUR", "300.00", 6, 10), processing])]),
            ),
        json!([holding("EUR", "700.00", "0.0")]),
        json!([]),
    );

    sync(&account, true).await?;

    assert_eq!(balances_of(&account).await?[0].invested_amount, Some(70_000));

    Ok(())
}

#[laravel::test]
async fn returns_null_invested_amount_when_no_deposit_or_withdrawal_history(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        faked(),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCEUR", "50000.00")]),
    );

    sync(&account, false).await?;

    let balance = &balances_of(&account).await?[0];
    assert_eq!(balance.balance, 5_000_000);
    assert_eq!(balance.invested_amount, None);

    Ok(())
}

#[laravel::test]
async fn converts_stablecoin_deposits_to_fiat_for_invested_amount(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        rates(
            faked().with(
                DEPOSITS,
                pages([json!([
                    record("USDT", "1000.00", 1, 0, 30),
                    record("USDC", "500.00", 1, 0, 20)
                ])]),
            ),
            "eur",
            json!({ "usd": 1.10 }),
        ),
        json!([holding("USDT", "1500.00", "0.0")]),
        json!([pair("EURUSDT", "1.10")]),
    );

    sync(&account, true).await?;

    // 1500 USD / 1.10
    assert_eq!(balances_of(&account).await?[0].invested_amount, Some(136_364));

    Ok(())
}

#[laravel::test]
async fn paginates_within_a_window_when_deposit_history_hits_the_1000_record_limit(
    _app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let full_page: Vec<Value> = (0..1000).map(|_| record("EUR", "1.00", 1, 0, 10)).collect();
    let binance = binance_answering(
        faked().with(
            DEPOSITS,
            pages([json!(full_page), json!([record("EUR", "500.00", 1, 0, 5)])]),
        ),
        json!([holding("EUR", "1500.00", "0.0")]),
        json!([]),
    );

    sync(&account, true).await?;

    assert_eq!(balances_of(&account).await?[0].invested_amount, Some(150_000));
    let first_window: Vec<_> = binance
        .sent()
        .into_iter()
        .filter(|request| request.url().contains("deposit/hisrec"))
        .take(2)
        .map(|request| request.url().contains("offset=1000&"))
        .collect();
    assert_eq!(first_window, [false, true]);

    Ok(())
}

#[laravel::test]
async fn fetches_deposits_from_older_windows_when_recent_window_is_empty(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    let _binance = binance_answering(
        faked().with(
            DEPOSITS,
            pages([json!([]), json!([record("EUR", "1000.00", 1, 0, 120)])]),
        ),
        json!([holding("EUR", "1000.00", "0.0")]),
        json!([]),
    );

    sync(&account, true).await?;

    assert_eq!(balances_of(&account).await?[0].invested_amount, Some(100_000));

    Ok(())
}

#[laravel::test]
async fn subsequent_sync_reuses_last_invested_amount_instead_of_recalculating(
    _app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date() - 1.days(),
        balance: 5_000_000,
        invested_amount: Some(300_000),
        ..
    })
    .await?;
    let binance = binance_answering(
        faked(),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCEUR", "50000.00")]),
    );

    sync(&account, false).await?;

    let today = balance_on(&account, 0).await?;
    assert_eq!(today.balance, 5_000_000);
    assert_eq!(today.invested_amount, Some(300_000));
    binance.assert_not_sent(|request| request.url().contains("/capital/"));

    Ok(())
}

#[laravel::test]
async fn signs_each_request_with_its_query_and_the_api_key(_app: Application) -> laravel::Result<()> {
    let binance = faked().with(ACCOUNT, json!({ "balances": [] }));

    BinanceClient::new("the-key", "the-secret").account().await?;

    let sent = binance.sent();
    let url = sent[0].url();
    let (query, signature) = url
        .split_once('?')
        .and_then(|(_, query)| query.rsplit_once("&signature="))
        .expect("a signed query");
    assert!(query.starts_with("omitZeroBalances=true&timestamp="));
    assert_eq!(signature, binance::sign(query, "the-secret"));
    assert_eq!(sent[0].header("X-MBX-APIKEY"), Some("the-key"));

    Ok(())
}

#[laravel::test]
async fn a_binance_rate_limit_is_retried_with_backoff_on_the_ticker_too(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let binance = faked().with(
        TICKER,
        http::sequence()
            .push(http::response().status(429).json(json!({ "code": -1003 })))
            .push(json!([pair("BTCEUR", "1")])),
    );

    let ticker = BinanceClient::new("key", "secret").ticker_prices().await?;

    assert_eq!(ticker, json!([pair("BTCEUR", "1")]));
    assert_eq!(binance.sent().len(), 2);

    Ok(())
}

/// `job syncs historical balances via the service`: half a year of snapshots, as on a first sync.
#[laravel::test]
async fn job_syncs_historical_balances_via_the_service(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = binance_account("EUR").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date() - 3.days(),
        balance: 1,
        ..
    })
    .await?;
    let binance = rates(
        faked().with(SNAPSHOTS, json!({ "snapshotVos": [snapshot(1, "1.0")] })),
        "eur",
        json!({ "btc": 0.000_02 }),
    );

    app.job(SyncBinanceHistoricalBalancesJob {
        account: account.clone(),
    })
    .await
    .assert_succeeded();

    assert_eq!(balance_on(&account, 1).await?.balance, 5_000_000);
    let windows = binance
        .sent()
        .into_iter()
        .filter(|request| request.url().contains("accountSnapshot"))
        .count();
    assert_eq!(windows, 6);

    Ok(())
}

#[laravel::test]
async fn job_does_nothing_if_account_has_no_banking_connection(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id, banking_connection_id: None }).await?;
    let binance = faked();

    app.job(SyncBinanceHistoricalBalancesJob { account })
        .await
        .assert_succeeded();

    binance.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn job_does_nothing_if_connection_is_not_binance(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
    })
    .await?;
    let binance = faked();

    app.job(SyncBinanceHistoricalBalancesJob { account })
        .await
        .assert_succeeded();

    binance.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn failed_method_logs_error_but_does_not_update_connection_status(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let logs = Logs::capture();
    let (connection, account) = binance_account("EUR").await?;

    let binance = faked();

    SyncBinanceHistoricalBalancesJob {
        account: account.clone(),
    }
    .died(&laravel::Error::msg("API rate limit"))
    .await?;

    let account_id = account.id.to_string();
    let errors = logs.at(Level::ERROR);
    assert!(
        errors.iter().any(|logged| {
            logged.field("message") == Some("Binance historical balance sync failed")
                && logged.field("account_id") == Some(account_id.as_str())
        }),
        "{errors:?}"
    );
    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection");
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    binance.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn binance_first_sync_gets_current_balance_immediately_and_dispatches_historical_job(
    app: Application,
) -> laravel::Result<()> {
    let queued = queue::fake().only::<SyncBinanceHistoricalBalancesJob>();
    let (connection, account) = binance_account("EUR").await?;
    let mut connection = connection;
    connection
        .update()
        .last_synced_at(None::<laravel::time::Timestamp>)
        .await?;
    let binance = binance_answering(
        faked(),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCEUR", "50000.00")]),
    );

    app.job(SyncBankingConnectionJob {
        banking_connection: connection,
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    })
    .await
    .assert_succeeded();

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance, 5_000_000);
    let pushed = queued.pushed::<SyncBinanceHistoricalBalancesJob>();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].account.id, account.id);
    assert_eq!(pushed[0].delay(), 30.seconds());
    binance.assert_not_sent(|request| request.url().contains("accountSnapshot"));

    Ok(())
}

#[laravel::test]
async fn binance_subsequent_sync_does_not_dispatch_historical_job(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let queued = queue::fake().only::<SyncBinanceHistoricalBalancesJob>();
    let (connection, account) = binance_account("EUR").await?;
    let connection = {
        let mut connection = connection;
        connection
            .update()
            .last_synced_at(Some(laravel::now().timestamp() - 24.hours()))
            .await?;
        connection
    };
    let _binance = binance_answering(
        faked(),
        json!([holding("BTC", "1.0", "0.0")]),
        json!([pair("BTCEUR", "50000.00")]),
    );

    app.job(SyncBankingConnectionJob {
        banking_connection: connection,
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    })
    .await
    .assert_succeeded();

    assert_eq!(balances_of(&account).await?.len(), 1);
    queued.assert_not_pushed::<SyncBinanceHistoricalBalancesJob>();

    Ok(())
}
