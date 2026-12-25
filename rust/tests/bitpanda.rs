//! Bitpanda: syncing an account's portfolio value and invested amount
//! (`BitpandaBalanceSyncTest.php`), the sync job over a Bitpanda connection, and its client's rate
//! limit retries. Bitpanda is faked: no test reaches it.

use app::enums::{BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, User};
use app::services::banking::BankingError;
use app::services::banking::bitpanda::{self, BitpandaClient};
use app::services::currency_api::CurrencyApi;
use app::support::sleep;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const TICKER: &str = "api.bitpanda.com/v1/ticker";
const WALLETS: &str = "api.bitpanda.com/v1/wallets";
const FIAT_WALLETS: &str = "api.bitpanda.com/v1/fiatwallets";
const FIAT_TRANSACTIONS: &str = "api.bitpanda.com/v1/fiatwallets/transactions*";

async fn bitpanda_account(currency: &str) -> laravel::Result<Account> {
    let user = create!(User::factory().onboarded() { currency_code: currency }).await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::Bitpanda) {
        user_id: user.id,
    })
    .await?;

    create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("bitpanda-portfolio".to_owned()),
        currency_code: currency,
    })
    .await
}

async fn sync(account: &Account) -> laravel::Result<()> {
    bitpanda::sync_account(account, &BitpandaClient::new("test-key"), &mut CurrencyApi::default()).await
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await
}

async fn only_balance(account: &Account) -> laravel::Result<AccountBalance> {
    let balances = balances_of(account).await?;
    assert_eq!(balances.len(), 1, "one balance, for today");
    assert_eq!(balances[0].balance_date, laravel::now().date());

    Ok(balances[0].clone())
}

fn crypto(symbol: &str, balance: &str, deleted: bool) -> Value {
    json!({ "type": "wallet", "id": "wallet-1", "attributes": {
        "cryptocoin_id": "1", "cryptocoin_symbol": symbol, "balance": balance,
        "is_default": true, "name": format!("{symbol} wallet"), "deleted": deleted,
    } })
}

fn fiat(symbol: &str, balance: &str) -> Value {
    json!({ "type": "fiat_wallet", "id": "fiat-1", "attributes": {
        "fiat_id": "1", "fiat_symbol": symbol, "balance": balance, "name": format!("{symbol} Wallet"),
    } })
}

fn transaction(amount: &str, status: &str, fiat: &str) -> Value {
    json!({ "type": "fiat_wallet_transaction", "id": "tx-1", "attributes": {
        "amount": amount, "status": status, "fiat_id": fiat,
    } })
}

fn page(transactions: &[Value]) -> Value {
    json!({ "data": transactions, "meta": { "next_cursor": null }, "links": [] })
}

/// Bitpanda answering a sync: the ticker, the wallets, and every fiat transactions page alike.
fn bitpanda(ticker: Value, wallets: &[Value], fiat_wallets: &[Value]) -> http::HttpFake {
    http::fake()
        .with(TICKER, ticker)
        .with(WALLETS, json!({ "data": wallets }))
        .with(FIAT_TRANSACTIONS, page(&[]))
        .with(FIAT_WALLETS, json!({ "data": fiat_wallets }))
}

/// Bitpanda answering a sync with no wallets, the deposits and then the withdrawals pages given.
fn with_transactions(deposits: &[Value], withdrawals: &[Value]) -> http::HttpFake {
    http::fake()
        .with(TICKER, json!([]))
        .with(WALLETS, json!({ "data": [] }))
        .with(
            FIAT_TRANSACTIONS,
            http::sequence().push(page(deposits)).push(page(withdrawals)),
        )
        .with(FIAT_WALLETS, json!({ "data": [] }))
}

#[laravel::test]
async fn syncs_bitpanda_balance_with_crypto_and_fiat_wallets(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "50000.00", "USD": "55000.00" } }),
        &[crypto("BTC", "1.00000000", false)],
        &[fiat("EUR", "500.00000000")],
    );

    sync(&account).await?;

    // 1 BTC * 50000 EUR + 500 EUR fiat.
    assert_eq!(only_balance(&account).await?.balance, 5_050_000);

    Ok(())
}

#[laravel::test]
async fn prices_a_wallet_bitpanda_does_not_quote_in_the_user_currency_via_usd(
    _app: Application,
) -> laravel::Result<()> {
    let account = bitpanda_account("DKK").await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "50000.00", "USD": "55000.00" } }),
        &[crypto("BTC", "1.00000000", false)],
        &[],
    )
    .with("cdn.jsdelivr.net/*", json!({ "dkk": { "usd": 0.5 } }))
    .with("currency-api.pages.dev/*", json!({ "dkk": { "usd": 0.5 } }));

    sync(&account).await?;

    // 1 BTC * 55000 USD at dkk.usd = 0.5: without the USD hop the balance reads zero.
    assert_eq!(only_balance(&account).await?.balance, 11_000_000);

    Ok(())
}

#[laravel::test]
async fn syncs_bitpanda_balance_with_crypto_only(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(
        json!({ "ETH": { "EUR": "2000.00", "USD": "2200.00" } }),
        &[crypto("ETH", "5.00000000", false)],
        &[],
    );

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.balance, 1_000_000);

    Ok(())
}

#[laravel::test]
async fn syncs_bitpanda_balance_by_converting_fiat_wallets_to_newly_allowed_primary_currency(
    _app: Application,
) -> laravel::Result<()> {
    let account = bitpanda_account("ARS").await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "ARS": "70000000.00" } }),
        &[crypto("BTC", "0.01000000", false)],
        &[fiat("USD", "500.00000000")],
    )
    .with(
        "cdn.jsdelivr.net/*currencies/ars*",
        json!({ "ars": { "usd": 0.000_714_285_7 } }),
    );

    sync(&account).await?;

    #[allow(clippy::cast_possible_truncation, reason = "the expected minor units fit")]
    let expected = ((700_000.0 + (500.0 / 0.000_714_285_7)) * 100.0_f64).round() as i64;
    assert_eq!(only_balance(&account).await?.balance, expected);

    Ok(())
}

#[laravel::test]
async fn syncs_bitpanda_balance_including_bitpanda_specific_indices(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "56911.68" }, "BCI10": { "EUR": "10.40" }, "BCI5": { "EUR": "16.00" } }),
        &[
            crypto("BTC", "0.01000000", false),
            crypto("BCI10", "0.20000000", false),
            crypto("BCI5", "0.02000000", false),
        ],
        &[],
    );

    sync(&account).await?;

    // 569.1168 + 2.08 + 0.32 EUR.
    assert_eq!(only_balance(&account).await?.balance, 57_152);

    Ok(())
}

#[laravel::test]
async fn bitpanda_updates_existing_balance_for_same_date(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: laravel::now().date(),
        balance: 100_000,
    })
    .await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "50000.00" } }),
        &[crypto("BTC", "1.00000000", false)],
        &[],
    );

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.balance, 5_000_000);

    Ok(())
}

#[laravel::test]
async fn handles_empty_wallets_gracefully(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(json!([]), &[], &[]);

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.balance, 0);

    Ok(())
}

#[laravel::test]
async fn skips_deleted_crypto_wallets(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "50000.00" } }),
        &[crypto("BTC", "1.00000000", true)],
        &[],
    );

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.balance, 0);

    Ok(())
}

#[laravel::test]
async fn skips_zero_balance_fiat_wallets(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(
        json!([]),
        &[],
        &[fiat("EUR", "0.00000000"), fiat("EUR", "250.00000000")],
    );

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.balance, 25_000);

    Ok(())
}

#[laravel::test]
async fn uses_correct_currency_from_ticker_when_account_is_usd(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("USD").await?;
    let _bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "50000.00", "USD": "55000.00" } }),
        &[crypto("BTC", "1.00000000", false)],
        &[],
    );

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.balance, 5_500_000);

    Ok(())
}

#[laravel::test]
async fn calculates_invested_amount_from_fiat_deposit_and_withdrawal_history(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = http::fake()
        .with(TICKER, json!({ "BTC": { "EUR": "50000.00" } }))
        .with(WALLETS, json!({ "data": [crypto("BTC", "0.10000000", false)] }))
        .with(
            FIAT_TRANSACTIONS,
            http::sequence()
                .push(page(&[
                    transaction("1000.00", "finished", "EUR"),
                    transaction("500.00", "finished", "EUR"),
                ]))
                .push(page(&[transaction("200.00", "finished", "EUR")])),
        )
        .with(FIAT_WALLETS, json!({ "data": [] }));

    sync(&account).await?;

    let balance = only_balance(&account).await?;
    assert_eq!(balance.balance, 500_000);
    // Deposits (1000 + 500) less withdrawals (200).
    assert_eq!(balance.invested_amount, Some(130_000));

    Ok(())
}

#[laravel::test]
async fn only_counts_finished_fiat_transactions_for_invested_amount(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = with_transactions(
        &[
            transaction("1000.00", "finished", "EUR"),
            transaction("500.00", "pending", "EUR"),
        ],
        &[],
    );

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.invested_amount, Some(100_000));

    Ok(())
}

#[laravel::test]
async fn converts_bitpanda_fiat_transactions_that_do_not_match_the_target_currency_for_invested_amount(
    _app: Application,
) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = with_transactions(
        &[
            transaction("1000.00", "finished", "EUR"),
            transaction("500.00", "finished", "USD"),
            transaction("250.00", "finished", "EUR"),
        ],
        &[],
    )
    .with("cdn.jsdelivr.net/*currencies/eur*", json!({ "eur": { "usd": 1.10 } }));

    sync(&account).await?;

    // 1000 EUR + 250 EUR + 500 USD / 1.10.
    assert_eq!(only_balance(&account).await?.invested_amount, Some(170_455));

    Ok(())
}

#[laravel::test]
async fn converts_bitpanda_fiat_transactions_to_newly_allowed_primary_currency_for_invested_amount(
    _app: Application,
) -> laravel::Result<()> {
    let account = bitpanda_account("ARS").await?;
    let _bitpanda = with_transactions(
        &[
            transaction("1000.00", "finished", "USD"),
            transaction("250.00", "finished", "ARS"),
        ],
        &[],
    )
    .with(
        "cdn.jsdelivr.net/*currencies/ars*",
        json!({ "ars": { "usd": 0.000_714_285_7 } }),
    );

    sync(&account).await?;

    #[allow(clippy::cast_possible_truncation, reason = "the expected minor units fit")]
    let expected = (((1000.0 / 0.000_714_285_7) + 250.0) * 100.0_f64).round() as i64;
    assert_eq!(only_balance(&account).await?.invested_amount, Some(expected));

    Ok(())
}

#[laravel::test]
async fn returns_null_invested_amount_when_no_fiat_transactions_exist(_app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let _bitpanda = bitpanda(json!([]), &[], &[]);

    sync(&account).await?;

    assert_eq!(only_balance(&account).await?.invested_amount, None);

    Ok(())
}

#[laravel::test]
async fn bitpanda_sync_calls_balance_sync_service_and_updates_last_synced_at(app: Application) -> laravel::Result<()> {
    let account = bitpanda_account("EUR").await?;
    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(account.banking_connection_id.expect("a connection")))
        .first()
        .await?
        .expect("the connection");
    let bitpanda = bitpanda(
        json!({ "BTC": { "EUR": "50000.00" } }),
        &[crypto("BTC", "0.50000000", false)],
        &[fiat("EUR", "200.00000000")],
    );

    app.job(SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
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
        bitpanda
            .sent()
            .iter()
            .all(|request| request.header("x-api-key").is_some()),
        "every request carries the API key"
    );

    Ok(())
}

#[laravel::test]
async fn a_rate_limited_request_is_retried_after_the_backoff(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let too_many = || {
        http::response()
            .status(429)
            .json(json!({ "message": "Too many requests" }))
    };
    let bitpanda = http::fake().with(
        WALLETS,
        http::sequence()
            .push(too_many())
            .push(too_many())
            .push(json!({ "data": [] })),
    );

    let wallets = BitpandaClient::new("test-key").crypto_wallets().await?;

    assert_eq!(wallets, json!({ "data": [] }));
    assert_eq!(bitpanda.sent().len(), 3);

    Ok(())
}

#[laravel::test]
async fn a_rate_limit_outlasting_the_retries_stays_a_request_error(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let bitpanda = http::fake().with(
        WALLETS,
        http::response()
            .status(429)
            .json(json!({ "message": "Too many requests" })),
    );

    let result = BitpandaClient::new("test-key").crypto_wallets().await;

    let Err(error @ BankingError::Http(_)) = result else {
        panic!("a request error");
    };
    assert_eq!(error.response().map(|response| response.status().as_u16()), Some(429));
    assert_eq!(bitpanda.sent().len(), 4, "the first try and three retries");

    Ok(())
}

#[laravel::test]
async fn fiat_transactions_are_walked_by_cursor_and_listed_oldest_first(_app: Application) -> laravel::Result<()> {
    let bitpanda = http::fake().with(
        FIAT_TRANSACTIONS,
        http::sequence()
            .push(json!({ "data": [transaction("3", "finished", "EUR")], "meta": { "next_cursor": "c/2+x y" } }))
            .push(json!({ "data": [transaction("1", "finished", "EUR")], "meta": { "next_cursor": null } })),
    );

    let transactions = BitpandaClient::new("test-key").all_fiat_transactions("deposit").await?;

    let amounts: Vec<&Value> = transactions
        .iter()
        .map(|transaction| &transaction["attributes"]["amount"])
        .collect();
    assert_eq!(amounts, [&json!("1"), &json!("3")]);
    let urls: Vec<String> = bitpanda
        .sent()
        .iter()
        .map(|request| request.url().to_string())
        .collect();
    assert_eq!(
        urls,
        [
            "https://api.bitpanda.com/v1/fiatwallets/transactions?page_size=100&type=deposit",
            "https://api.bitpanda.com/v1/fiatwallets/transactions?page_size=100&type=deposit&cursor=c%2F2%2Bx%20y",
        ]
    );

    Ok(())
}
