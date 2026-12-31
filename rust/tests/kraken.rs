//! Kraken: syncing an account's portfolio value and invested amount from the ledger, its client's
//! signing, error mapping and rate limit retries, and the sync job over a Kraken connection. Kraken
//! is faked: no test reaches it.

use app::enums::{BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, User};
use app::services::banking::BankingError;
use app::services::banking::kraken::{self, KrakenClient};
use app::services::currency_api::CurrencyApi;
use app::support::sleep;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::{self as http, Request};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256, Sha512};

const TICKER: &str = "api.kraken.com/0/public/Ticker";
const BALANCE: &str = "api.kraken.com/0/private/Balance";
const LEDGERS: &str = "api.kraken.com/0/private/Ledgers";

/// 2026-01-01 00:00 UTC: a day the rate provider has rates for.
const NEW_YEAR: i64 = 1_767_225_600;

async fn kraken_account() -> laravel::Result<(BankingConnection, Account)> {
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::Kraken) {
        user_id: user.id,
    })
    .await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("kraken-portfolio".to_owned()),
        currency_code: "EUR",
    })
    .await?;

    Ok((connection, account))
}

async fn fresh(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection"))
}

/// The account synced with the connection as stored.
async fn sync(connection: &BankingConnection, account: &Account, is_first_sync: bool) -> laravel::Result<()> {
    let mut connection = fresh(connection).await?;
    let secret = |value: Option<String>| value.unwrap_or_default();
    let client = KrakenClient::new(
        secret(connection.api_token.as_ref().map(|key| key.as_str().to_owned())),
        secret(connection.api_secret.as_ref().map(|key| key.as_str().to_owned())),
    );
    kraken::sync_account(
        &mut connection,
        account,
        &client,
        &mut CurrencyApi::default(),
        is_first_sync,
    )
    .await?;

    Ok(())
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

    Ok(balances[0].clone())
}

async fn todays_balance(account: &Account) -> laravel::Result<AccountBalance> {
    let today = laravel::now().date();
    let balances = balances_of(account).await?;

    Ok(balances
        .into_iter()
        .find(|balance| balance.balance_date == today)
        .expect("today's balance"))
}

/// A field of a signed request's form body.
fn form_field(request: &Request, name: &str) -> Option<String> {
    String::from_utf8_lossy(request.body()).split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.to_owned())
    })
}

fn ledger_entry(asset: &str, amount: &str, time: f64, kind: &str) -> Value {
    json!({ "refid": "R", "time": time, "type": kind, "subtype": "", "asset": asset, "amount": amount, "fee": "0" })
}

/// Kraken answering a sync, the ledger per entry type.
fn fake_kraken(balances: Value, ticker: &[(&str, &str)], deposits: Value, withdrawals: Value) -> http::HttpFake {
    let ticker: Map<String, Value> = ticker
        .iter()
        .map(|(pair, price)| ((*pair).to_owned(), json!({ "c": [price, "1.0"] })))
        .collect();
    http::fake()
        .with(TICKER, json!({ "error": [], "result": ticker }))
        .with(BALANCE, json!({ "error": [], "result": balances }))
        .with(LEDGERS, move |request: &Request| {
            let entries = if form_field(request, "type").as_deref() == Some("deposit") {
                &deposits
            } else {
                &withdrawals
            };
            let count = entries.as_object().map_or(0, Map::len);
            json!({ "error": [], "result": { "ledger": entries, "count": count } })
        })
}

/// The rate provider valuing one unit of each currency in euros, on any day or on the day given
/// (`"BTC:2026-01-06"`). The provider answers a target currency's rates, the units of each source
/// one euro buys.
fn with_rates(fake: http::HttpFake, rates: &[(&str, f64)]) -> http::HttpFake {
    let mut dated: Vec<(String, Map<String, Value>)> = Vec::new();
    let mut any_day = Map::new();
    for (key, euros) in rates {
        let (source, date) = key
            .split_once(':')
            .map_or((*key, None), |(source, date)| (source, Some(date)));
        let rate = json!(1.0 / euros);
        match date {
            Some(date) => match dated.iter_mut().find(|(day, _)| day == date) {
                Some((_, rates)) => {
                    rates.insert(source.to_lowercase(), rate);
                }
                None => dated.push((date.to_owned(), Map::from_iter([(source.to_lowercase(), rate)]))),
            },
            None => {
                any_day.insert(source.to_lowercase(), rate);
            }
        }
    }
    let fake = dated.into_iter().fold(fake, |fake, (date, rates)| {
        fake.with(&format!("*currency-api@{date}/*"), json!({ "eur": rates }))
    });

    fake.with("*currency-api*", json!({ "eur": any_day }))
}

#[laravel::test]
async fn collapses_staked_and_legacy_codes_onto_one_asset_priced_with_kraken_pairs(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    let _kraken = fake_kraken(
        json!({ "XXBT": "0.5", "XBT.M": "0.5", "DOT": "10", "DOT.S": "10", "ETH2.S": "1", "ZEUR": "100", "EUR.HOLD": "50" }),
        &[("XXBTZEUR", "50000"), ("DOTEUR", "5"), ("XETHZEUR", "2000")],
        json!({}),
        json!({}),
    );

    sync(&connection, &account, true).await?;

    // 1 BTC * 50000 + 20 DOT * 5 + 1 ETH * 2000 + 150 EUR
    assert_eq!(only_balance(&account).await?.balance, 5_225_000);

    Ok(())
}

#[laravel::test]
async fn prices_an_asset_without_a_pair_in_the_account_currency_through_its_usd_pair(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    let _kraken = with_rates(
        fake_kraken(json!({ "SOL": "2" }), &[("SOLUSD", "100")], json!({}), json!({})),
        &[("USD", 0.5)],
    );

    sync(&connection, &account, true).await?;

    assert_eq!(only_balance(&account).await?.balance, 10_000);

    Ok(())
}

#[laravel::test]
async fn falls_back_to_the_rate_provider_under_its_own_code_for_an_asset_kraken_does_not_quote(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    let _kraken = with_rates(
        fake_kraken(json!({ "XXDG": "100" }), &[], json!({}), json!({})),
        &[("DOGE", 0.1)],
    );

    sync(&connection, &account, true).await?;

    assert_eq!(only_balance(&account).await?.balance, 1_000);

    Ok(())
}

#[laravel::test]
async fn records_the_balance_even_when_the_portfolio_is_empty(_app: Application) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    let _kraken = fake_kraken(json!([]), &[], json!({}), json!({}));

    sync(&connection, &account, true).await?;

    assert_eq!(only_balance(&account).await?.balance, 0);

    Ok(())
}

#[laravel::test]
async fn counts_fiat_and_crypto_deposits_minus_withdrawals_at_their_date_as_invested_amount(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    // Monday 2026-01-05 10:00 UTC.
    let monday = NEW_YEAR + 4 * 86_400 + 10 * 3_600;
    #[allow(clippy::cast_precision_loss)]
    let day = |days: i64| (monday + days * 86_400) as f64;
    let _kraken = with_rates(
        fake_kraken(
            json!([]),
            &[],
            json!({
                "L1": ledger_entry("ZEUR", "1000.0", day(0), "deposit"),
                "L2": ledger_entry("XXBT", "0.1", day(1), "deposit"),
            }),
            json!({ "L3": ledger_entry("ZUSD", "-200.0", day(2) + 0.5, "withdrawal") }),
        ),
        &[("BTC:2026-01-06", 40_000.0), ("USD:2026-01-07", 0.9)],
    );

    sync(&connection, &account, true).await?;

    // 1000 + 0.1 * 40000 - 200 * 0.9
    assert_eq!(only_balance(&account).await?.invested_amount, Some(482_000));
    assert_eq!(
        fresh(&connection).await?.ledger_synced_until,
        Some(Timestamp::from_second(monday + 2 * 86_400 + 1)?)
    );

    Ok(())
}

#[laravel::test]
async fn prices_a_deposit_the_rate_provider_cannot_value_on_its_date_at_todays_kraken_price(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    let _kraken = with_rates(
        fake_kraken(
            json!([]),
            &[("PEPEEUR", "0.001")],
            json!({ "L1": ledger_entry("PEPE", "1000000", 1_700_000_000.0, "deposit") }),
            json!({}),
        ),
        &[],
    );

    sync(&connection, &account, true).await?;

    assert_eq!(only_balance(&account).await?.invested_amount, Some(100_000));

    Ok(())
}

#[laravel::test]
async fn prices_a_nano_deposit_at_its_date_under_the_rate_providers_xno_code(_app: Application) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    // 2026-12-28 10:00 UTC.
    #[allow(clippy::cast_precision_loss)]
    let deposited_at = (NEW_YEAR + 361 * 86_400 + 10 * 3_600) as f64;
    let _kraken = with_rates(
        fake_kraken(
            json!({ "NANO": "100" }),
            &[("NANOEUR", "0.3")],
            json!({ "L1": ledger_entry("NANO", "100", deposited_at, "deposit") }),
            json!({}),
        ),
        &[("XNO:2026-12-28", 0.2)],
    );

    sync(&connection, &account, true).await?;

    // Worth 100 * 0.3 today on Kraken, 100 * 0.2 the day it was deposited.
    let balance = only_balance(&account).await?;
    assert_eq!(balance.balance, 3_000);
    assert_eq!(balance.invested_amount, Some(2_000));

    Ok(())
}

#[laravel::test]
async fn a_staking_move_booked_as_withdrawal_plus_a_staked_deposit_cancels_out(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    #[allow(clippy::cast_precision_loss)]
    let at = |seconds: i64| (NEW_YEAR + seconds) as f64;
    let _kraken = with_rates(
        fake_kraken(
            json!([]),
            &[],
            json!({
                "L1": ledger_entry("ZEUR", "500", at(0), "deposit"),
                "L2": ledger_entry("DOT.S", "10", at(100), "deposit"),
            }),
            json!({ "L3": ledger_entry("DOT", "-10", at(100), "withdrawal") }),
        ),
        &[("DOT", 5.0)],
    );

    sync(&connection, &account, true).await?;

    assert_eq!(only_balance(&account).await?.invested_amount, Some(50_000));

    Ok(())
}

/// The connection's cursor at 1_700_000_000, and yesterday's invested amount.
async fn synced_before(connection: &BankingConnection, account: &Account, invested: i64) -> laravel::Result<()> {
    fresh(connection)
        .await?
        .update()
        .ledger_synced_until(Some(Timestamp::from_second(1_700_000_000)?))
        .await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date().yesterday()?,
        balance: 0,
        invested_amount: Some(invested),
        ..
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn an_incremental_sync_only_fetches_entries_after_the_cursor_and_adds_them_to_the_last_invested_amount(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    synced_before(&connection, &account, 100_000).await?;
    let kraken = fake_kraken(
        json!([]),
        &[],
        json!({ "L9": ledger_entry("ZEUR", "250", 1_700_000_500.2, "deposit") }),
        json!({}),
    );

    sync(&connection, &account, false).await?;

    assert_eq!(todays_balance(&account).await?.invested_amount, Some(125_000));
    assert_eq!(
        fresh(&connection).await?.ledger_synced_until,
        Some(Timestamp::from_second(1_700_000_501)?)
    );
    assert!(kraken.sent().iter().any(|request| {
        request.url().contains("Ledgers") && form_field(request, "start").as_deref() == Some("1700000000")
    }));

    Ok(())
}

#[laravel::test]
async fn a_sync_begun_with_replaced_credentials_does_not_bring_their_ledger_cursor_back(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    synced_before(&connection, &account, 100_000).await?;
    let _kraken = fake_kraken(json!([]), &[], json!({}), json!({}));
    let mut held_by_the_sync = fresh(&connection).await?;
    // As saving new credentials leaves it.
    fresh(&connection)
        .await?
        .update()
        .api_token(Some("another-key"))
        .ledger_synced_until(None::<Timestamp>)
        .await?;

    kraken::sync_account(
        &mut held_by_the_sync,
        &account,
        &KrakenClient::new("test-key".to_owned(), "c2VjcmV0".to_owned()),
        &mut CurrencyApi::default(),
        false,
    )
    .await?;

    assert_eq!(fresh(&connection).await?.ledger_synced_until, None);

    Ok(())
}

#[laravel::test]
async fn an_incremental_sync_with_no_new_entries_carries_the_last_invested_amount_forward(
    _app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    synced_before(&connection, &account, 100_000).await?;
    let _kraken = fake_kraken(json!([]), &[], json!({}), json!({}));

    sync(&connection, &account, false).await?;

    assert_eq!(todays_balance(&account).await?.invested_amount, Some(100_000));
    assert_eq!(
        fresh(&connection).await?.ledger_synced_until,
        Some(Timestamp::from_second(1_700_000_000)?)
    );

    Ok(())
}

#[laravel::test]
async fn a_forced_full_sync_walks_the_whole_ledger_again(_app: Application) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    synced_before(&connection, &account, 999_999).await?;
    let kraken = fake_kraken(
        json!([]),
        &[],
        json!({ "L1": ledger_entry("ZEUR", "300", 1_600_000_000.0, "deposit") }),
        json!({}),
    );

    sync(&connection, &account, true).await?;

    assert_eq!(todays_balance(&account).await?.invested_amount, Some(30_000));
    assert!(
        kraken
            .sent()
            .iter()
            .all(|request| form_field(request, "start").is_none())
    );

    Ok(())
}

#[laravel::test]
async fn walks_every_ledger_page(_app: Application) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    #[allow(clippy::cast_precision_loss)]
    let page = |from: i64, count: i64| -> Value {
        (from..from + count)
            .map(|index| {
                (
                    format!("L{index}"),
                    ledger_entry("ZEUR", "1", (1_700_000_000 + index) as f64, "deposit"),
                )
            })
            .collect::<Map<String, Value>>()
            .into()
    };
    let _kraken = http::fake()
        .with(TICKER, json!({ "error": [], "result": [] }))
        .with(BALANCE, json!({ "error": [], "result": [] }))
        .with(LEDGERS, move |request: &Request| {
            if form_field(request, "type").as_deref() == Some("withdrawal") {
                return json!({ "error": [], "result": { "ledger": [], "count": 0 } });
            }
            let rows = if form_field(request, "ofs").as_deref() == Some("0") {
                page(0, 50)
            } else {
                page(50, 10)
            };
            json!({ "error": [], "result": { "ledger": rows, "count": 60 } })
        });

    sync(&connection, &account, true).await?;

    assert_eq!(only_balance(&account).await?.invested_amount, Some(6_000));

    Ok(())
}

#[laravel::test]
async fn signs_private_requests_with_kraken_api_sign_and_a_strictly_increasing_nonce(
    _app: Application,
) -> laravel::Result<()> {
    let kraken = fake_kraken(json!([]), &[], json!({}), json!({}));
    let secret = STANDARD.encode("super-secret");
    let client = KrakenClient::new("the-key", secret.clone());

    client.balance().await?;
    client.balance().await?;

    let mut nonces = Vec::new();
    for request in kraken.sent() {
        let nonce = form_field(&request, "nonce").expect("a nonce");
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let digest = Sha256::digest(format!("{nonce}{body}").as_bytes());
        let mut mac = Hmac::<Sha512>::new_from_slice(b"super-secret").expect("a key");
        mac.update(b"/0/private/Balance");
        mac.update(&digest);
        assert_eq!(request.header("API-Key"), Some("the-key"));
        assert_eq!(
            request.header("API-Sign"),
            Some(STANDARD.encode(mac.finalize().into_bytes()).as_str())
        );
        nonces.push(nonce.parse::<i64>()?);
    }

    assert_eq!(nonces.len(), 2);
    assert!(nonces[1] > nonces[0]);

    Ok(())
}

#[laravel::test]
async fn kraken_errors_returned_with_a_200_map_onto_the_statuses_the_sync_job_acts_on(
    _app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    for (error, status) in [
        ("EAPI:Invalid key", 401),
        ("EAPI:Invalid signature", 401),
        ("EGeneral:Permission denied", 401),
        ("EAPI:Rate limit exceeded", 429),
        ("EGeneral:Too many requests", 429),
    ] {
        let _kraken = http::fake().with("api.kraken.com/*", json!({ "error": [error] }));

        let failure = KrakenClient::new("key", STANDARD.encode("secret"))
            .balance()
            .await
            .expect_err("a RequestException");

        assert_eq!(failure.stored_class(), "Illuminate\\Http\\Client\\RequestException");
        let reply = failure.failed_reply().expect("a response");
        assert_eq!(reply.status(), status, "{error}");
        assert!(reply.text().contains(error));
    }

    Ok(())
}

#[laravel::test]
async fn a_kraken_rate_limit_is_retried_with_backoff(_app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let kraken = http::fake().with(
        "api.kraken.com/*",
        http::sequence()
            .push(json!({ "error": ["EAPI:Rate limit exceeded"] }))
            .push(json!({ "error": [], "result": { "ZEUR": "1" } })),
    );

    let balance = KrakenClient::new("key", STANDARD.encode("secret")).balance().await?;

    assert_eq!(balance, json!({ "ZEUR": "1" }));
    assert_eq!(kraken.sent().len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_kraken_service_outage_is_transient(_app: Application) -> laravel::Result<()> {
    for error in ["EService:Unavailable", "EService:Busy", "EGeneral:Internal error"] {
        let _kraken = http::fake().with("api.kraken.com/*", json!({ "error": [error] }));

        let failure = KrakenClient::new("key", STANDARD.encode("secret")).balance().await;

        assert!(
            matches!(&failure, Err(BankingError::Transient(failure)) if failure.provider_code.as_deref() == Some(error)),
            "{error}: {failure:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn kraken_sync_stores_the_portfolio_and_invested_amount_and_advances_the_ledger_cursor(
    app: Application,
) -> laravel::Result<()> {
    let (connection, account) = kraken_account().await?;
    let _kraken = http::fake()
        .with(
            TICKER,
            json!({ "error": [], "result": { "XXBTZEUR": { "c": ["50000.0", "1"] } } }),
        )
        .with(
            BALANCE,
            json!({ "error": [], "result": { "XXBT": "0.5", "ZEUR": "200.0" } }),
        )
        .with(
            LEDGERS,
            http::sequence()
                .push(json!({ "error": [], "result": { "count": 1, "ledger": {
                    "L1": { "refid": "R1", "time": 1_700_000_000.25, "type": "deposit", "subtype": "", "asset": "ZEUR", "amount": "1000.0", "fee": "0" },
                } } }))
                .push(json!({ "error": [], "result": { "count": 0, "ledger": [] } })),
        );

    app.job(SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    })
    .await
    .assert_succeeded();

    let synced = fresh(&connection).await?;
    let balance = only_balance(&account).await?;
    assert!(
        synced
            .last_synced_at
            .is_some_and(|at: Timestamp| at > laravel::now().timestamp() - 1.minute())
    );
    assert_eq!(synced.ledger_synced_until, Some(Timestamp::from_second(1_700_000_001)?));
    assert_eq!(balance.balance, 2_520_000);
    assert_eq!(balance.invested_amount, Some(100_000));

    Ok(())
}
