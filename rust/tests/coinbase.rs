//! Coinbase: syncing an account's portfolio value and its monthly history
//! (`CoinbaseBalanceSyncTest.php`), the JWT each request is signed with, and the sync job over a
//! Coinbase connection. Coinbase is faked: no test reaches it.

mod support;

use app::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, BankingSyncLog, User};
use app::services::banking::coinbase::{self, CoinbaseClient};
use app::services::currency_api::CurrencyApi;
use app::support::sleep;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::http::client::{self as http, HttpFake, Request};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use ring::rand::SystemRandom;
use ring::signature::{self, EcdsaKeyPair, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};
use serde_json::{Value, json};

const ACCOUNTS: &str = "api.coinbase.com/api/v3/brokerage/accounts*";
const BEST_BID_ASK: &str = "api.coinbase.com/api/v3/brokerage/best_bid_ask*";
const KEY_NAME: &str = "organizations/org/apiKeys/key";

/// `testEcPrivateKey()`: a throwaway P-256 key in PKCS#8 PEM, as `openssl_pkey_export()` writes it.
fn test_ec_private_key() -> String {
    let der = EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
        .expect("a generated key");
    let body = STANDARD.encode(der.as_ref());
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|chunk| std::str::from_utf8(chunk).expect("base64 is ASCII"))
        .collect();

    format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        lines.join("\n")
    )
}

async fn coinbase_account(currency: &str) -> laravel::Result<(BankingConnection, Account)> {
    let user = create!(User::factory().onboarded() { currency_code: currency }).await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::Coinbase) {
        user_id: user.id,
    })
    .await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("coinbase-portfolio".to_owned()),
        currency_code: currency,
    })
    .await?;

    Ok((connection, account))
}

/// `$service->sync($account, $client, $isFirstSync, $backfillMissingHistory)`.
async fn sync(account: &Account, is_first_sync: bool, backfill: bool) -> laravel::Result<()> {
    let client = CoinbaseClient::new(KEY_NAME, test_ec_private_key());
    coinbase::sync_account(account, &client, &mut CurrencyApi::default(), is_first_sync, backfill).await
}

/// A fake that refuses any request no test answers, so none can reach Coinbase.
fn faked() -> HttpFake {
    http::fake().prevent_stray_requests()
}

fn wallet(currency: &str, available: &str) -> Value {
    json!({
        "uuid": format!("cb-{currency}"),
        "name": currency,
        "currency": currency,
        "available_balance": { "value": available, "currency": currency },
        "hold": { "value": "0", "currency": currency },
        "active": true,
        "type": "ACCOUNT_TYPE_CRYPTO",
    })
}

fn wallets(wallets: Vec<Value>) -> Value {
    json!({ "accounts": wallets, "has_next": false, "cursor": "" })
}

fn book(product_id: &str, bid: &str, ask: &str) -> Value {
    json!({ "product_id": product_id, "bids": [{ "price": bid, "size": "1" }], "asks": [{ "price": ask, "size": "1" }] })
}

fn books(books: Vec<Value>) -> Value {
    json!({ "pricebooks": books })
}

/// Any rate the rate provider is asked for: one euro buys `usd_per_eur` dollars.
fn euro_rates(fake: HttpFake, usd_per_eur: f64) -> HttpFake {
    fake.with("*currencies/eur*", json!({ "eur": { "usd": usd_per_eur } }))
}

/// A candle a day, each closing at `close`, over the window a request asks for.
fn daily_candles(close: &'static str) -> impl Fn(&Request) -> Value {
    move |request: &Request| {
        let query = |name: &str| {
            request
                .url()
                .split(['?', '&'])
                .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
                .and_then(|value| value.parse::<i64>().ok())
                .expect("a window bound")
        };
        let (start, end) = (query("start"), query("end"));
        let candles: Vec<Value> = (start..=end)
            .step_by(86_400)
            .map(|time| json!({ "start": time.to_string(), "low": close, "high": close, "open": close, "close": close, "volume": "1.00" }))
            .collect();
        json!({ "candles": candles })
    }
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await
}

fn product_ids(request: &Request) -> Vec<String> {
    request
        .url()
        .split(['?', '&'])
        .filter_map(|pair| pair.strip_prefix("product_ids="))
        .map(ToOwned::to_owned)
        .collect()
}

#[laravel::test]
async fn syncs_coinbase_balance_with_crypto_and_fiat_wallets(_app: Application) -> laravel::Result<()> {
    let (_, account) = coinbase_account("EUR").await?;
    let _coinbase = faked()
        .with(ACCOUNTS, wallets(vec![wallet("BTC", "1.0"), wallet("EUR", "500.00")]))
        .with(BEST_BID_ASK, books(vec![book("BTC-EUR", "49900.00", "50100.00")]));

    sync(&account, false, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    // 1 BTC at the 50000 EUR mid, plus 500 EUR.
    assert_eq!(balances[0].balance, 5_050_000);
    assert_eq!(balances[0].balance_date, laravel::now().date());

    Ok(())
}

#[laravel::test]
async fn prices_an_asset_coinbase_only_quotes_in_usd_instead_of_dropping_it_from_the_balance(
    _app: Application,
) -> laravel::Result<()> {
    let (_, account) = coinbase_account("EUR").await?;
    let _coinbase = euro_rates(faked(), 2.0)
        .with(ACCOUNTS, wallets(vec![wallet("SOL", "2.0")]))
        .with(BEST_BID_ASK, |request: &Request| {
            if product_ids(request).contains(&"SOL-USD".to_owned()) {
                books(vec![book("SOL-USD", "100.00", "100.00")])
            } else {
                books(vec![])
            }
        });

    sync(&account, false, false).await?;

    // 2 SOL at 100 USD, a euro buying 2 dollars.
    assert_eq!(balances_of(&account).await?[0].balance, 10_000);

    Ok(())
}

#[laravel::test]
async fn mixes_fiat_quoted_and_usd_only_assets_in_one_balance(_app: Application) -> laravel::Result<()> {
    let (_, account) = coinbase_account("EUR").await?;
    let coinbase = euro_rates(faked(), 2.0)
        .with(ACCOUNTS, wallets(vec![wallet("BTC", "1.0"), wallet("SOL", "2.0")]))
        .with(BEST_BID_ASK, |request: &Request| {
            if product_ids(request).contains(&"SOL-USD".to_owned()) {
                books(vec![book("SOL-USD", "100.00", "100.00")])
            } else {
                books(vec![book("BTC-EUR", "50000.00", "50000.00")])
            }
        });

    sync(&account, false, false).await?;

    assert_eq!(balances_of(&account).await?[0].balance, 5_010_000);
    // The USD pass asks only for what the EUR book missed.
    let usd_pass: Vec<Vec<String>> = coinbase
        .sent()
        .iter()
        .filter(|request| request.url().contains("best_bid_ask"))
        .map(product_ids)
        .collect();
    assert_eq!(usd_pass, [vec!["BTC-EUR", "SOL-EUR"], vec!["SOL-USD"]]);

    Ok(())
}

#[laravel::test]
async fn settles_eurc_at_its_euro_peg_instead_of_asking_coinbase_to_quote_it(_app: Application) -> laravel::Result<()> {
    let (_, account) = coinbase_account("EUR").await?;
    let coinbase = faked()
        .with(ACCOUNTS, wallets(vec![wallet("BTC", "1.0"), wallet("EURC", "100.0")]))
        .with(BEST_BID_ASK, |request: &Request| {
            if request.url().contains("EURC") {
                http::response()
                    .status(400)
                    .json(json!({ "error": "invalid product_id provided: \"EURC-EUR\"" }))
            } else {
                http::response().json(books(vec![book("BTC-EUR", "50000.00", "50000.00")]))
            }
        });

    sync(&account, false, false).await?;

    assert_eq!(balances_of(&account).await?[0].balance, 5_010_000);
    coinbase.assert_not_sent(|request| request.url().contains("EURC"));

    Ok(())
}

#[laravel::test]
async fn prices_the_rest_of_the_portfolio_when_coinbase_rejects_one_product_id(
    _app: Application,
) -> laravel::Result<()> {
    let (_, account) = coinbase_account("EUR").await?;
    let coinbase = euro_rates(faked(), 2.0)
        .with(ACCOUNTS, wallets(vec![wallet("BTC", "1.0"), wallet("NOPE", "5.0")]))
        .with(BEST_BID_ASK, |request: &Request| {
            if request.url().contains("NOPE") {
                http::response()
                    .status(400)
                    .json(json!({ "error": "invalid product_id provided: \"NOPE-EUR\"" }))
            } else {
                http::response().json(books(vec![book("BTC-EUR", "50000.00", "50000.00")]))
            }
        });

    sync(&account, false, false).await?;

    // BTC survives the rejected batch: only the unquotable asset is lost.
    assert_eq!(balances_of(&account).await?[0].balance, 5_000_000);
    assert!(
        coinbase
            .sent()
            .iter()
            .any(|request| product_ids(request) == ["BTC-EUR"])
    );

    Ok(())
}

#[laravel::test]
async fn gives_up_on_a_rate_limited_price_batch_rather_than_retrying_every_asset(
    _app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let (_, account) = coinbase_account("EUR").await?;
    let coinbase = euro_rates(faked(), 2.0)
        .with(ACCOUNTS, wallets(vec![wallet("BTC", "1.0"), wallet("ETH", "1.0")]))
        .with(
            BEST_BID_ASK,
            http::response().status(429).json(json!({ "error": "rate limit" })),
        );

    sync(&account, false, false).await?;

    coinbase.assert_not_sent(|request| product_ids(request) == ["BTC-EUR"]);
    // Four attempts at the batch (10, 30 and 60 seconds apart), then the USD pass the same way.
    let batches = coinbase
        .sent()
        .iter()
        .filter(|request| request.url().contains("best_bid_ask"))
        .count();
    assert_eq!(batches, 8);

    Ok(())
}

#[laravel::test]
async fn first_sync_creates_twelve_monthly_coinbase_historical_balances(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-05-14T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let (_, account) = coinbase_account("EUR").await?;
    let _coinbase = faked()
        .with(ACCOUNTS, wallets(vec![wallet("BTC", "1.0"), wallet("EUR", "50.00")]))
        .with(
            "api.coinbase.com/api/v3/brokerage/products/BTC-EUR/candles*",
            daily_candles("100.00"),
        )
        .with(BEST_BID_ASK, books(vec![book("BTC-EUR", "200.00", "200.00")]));

    sync(&account, true, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 13);
    assert_eq!(balances[0].balance_date.to_string(), "2025-05-14");
    assert_eq!(balances[0].balance, 15_000);
    assert_eq!(balances[11].balance_date.to_string(), "2026-04-14");
    assert_eq!(balances[11].balance, 15_000);
    assert_eq!(balances[12].balance_date.to_string(), "2026-05-14");
    assert_eq!(balances[12].balance, 25_000);

    Ok(())
}

#[laravel::test]
async fn historical_sync_falls_back_to_usd_coinbase_candles_when_target_pair_is_unavailable(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-05-14T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let (_, account) = coinbase_account("EUR").await?;
    let _coinbase = euro_rates(faked(), 2.0)
        .with(ACCOUNTS, wallets(vec![wallet("SOL", "2.0")]))
        .with(
            "api.coinbase.com/api/v3/brokerage/products/SOL-EUR/candles*",
            http::response().status(404).json(json!({ "error": "not found" })),
        )
        .with(
            "api.coinbase.com/api/v3/brokerage/products/SOL-USD/candles*",
            daily_candles("100.00"),
        )
        .with(BEST_BID_ASK, books(vec![book("SOL-EUR", "50.00", "50.00")]));

    sync(&account, true, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 13);
    assert_eq!(balances[0].balance, 10_000);
    assert_eq!(balances[12].balance, 10_000);

    Ok(())
}

#[laravel::test]
async fn subsequent_sync_backfills_coinbase_monthly_history_when_missing(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-05-14T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let (_, account) = coinbase_account("USD").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date(),
        balance: 100_000,
        ..
    })
    .await?;
    let _coinbase = faked()
        .with(ACCOUNTS, wallets(vec![wallet("USDC", "1000.00")]))
        .with(BEST_BID_ASK, books(vec![]));

    sync(&account, false, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 13);
    assert_eq!(balances[0].balance_date.to_string(), "2025-05-14");
    assert_eq!(balances[0].balance, 100_000);
    assert_eq!(balances[11].balance_date.to_string(), "2026-04-14");
    assert_eq!(balances[12].balance_date.to_string(), "2026-05-14");

    Ok(())
}

#[laravel::test]
async fn a_sync_with_a_year_of_history_leaves_it_alone(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-05-14T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let (_, account) = coinbase_account("USD").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date() - 13.months(),
        balance: 5,
        ..
    })
    .await?;
    let _coinbase = faked()
        .with(ACCOUNTS, wallets(vec![wallet("USDC", "1000.00")]))
        .with(BEST_BID_ASK, books(vec![]));

    sync(&account, false, true).await?;

    assert_eq!(balances_of(&account).await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn treats_usd_stablecoins_as_usd_when_valuing(_app: Application) -> laravel::Result<()> {
    let (_, account) = coinbase_account("USD").await?;
    let coinbase = faked()
        .with(ACCOUNTS, wallets(vec![wallet("USDC", "1000.00")]))
        .with(BEST_BID_ASK, books(vec![]));

    sync(&account, false, false).await?;

    assert_eq!(balances_of(&account).await?[0].balance, 100_000);
    coinbase.assert_not_sent(|request| request.url().contains("best_bid_ask"));

    Ok(())
}

#[laravel::test]
async fn follows_the_accounts_cursor_while_coinbase_has_a_next_page(_app: Application) -> laravel::Result<()> {
    let (_, account) = coinbase_account("EUR").await?;
    let coinbase = faked().with(
        ACCOUNTS,
        http::sequence()
            .push(json!({ "accounts": [wallet("EUR", "1.00")], "has_next": true, "cursor": "next page" }))
            .push(wallets(vec![wallet("EUR", "2.00")])),
    );

    sync(&account, false, false).await?;

    assert_eq!(balances_of(&account).await?[0].balance, 300);
    let urls: Vec<String> = coinbase.sent().iter().map(|request| request.url().to_owned()).collect();
    assert_eq!(
        urls,
        [
            "https://api.coinbase.com/api/v3/brokerage/accounts?limit=250",
            "https://api.coinbase.com/api/v3/brokerage/accounts?limit=250&cursor=next%20page",
        ]
    );

    Ok(())
}

/// The JWT's header and claims, decoded, and whether its signature verifies with `verify`.
fn decoded_jwt(request: &Request, verify: impl Fn(&[u8], &[u8]) -> bool) -> (Value, Value, bool) {
    let token = request
        .header("Authorization")
        .and_then(|header| header.strip_prefix("Bearer "))
        .expect("a bearer token")
        .to_owned();
    let parts: Vec<&str> = token.split('.').collect();
    let part = |index: usize| -> Value {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[index]).expect("base64url")).expect("JSON")
    };
    let signed = format!("{}.{}", parts[0], parts[1]);
    let signature = URL_SAFE_NO_PAD.decode(parts[2]).expect("base64url");

    (part(0), part(1), verify(signed.as_bytes(), &signature))
}

#[laravel::test]
async fn signs_each_request_with_an_es256_jwt_for_an_organization_key(_app: Application) -> laravel::Result<()> {
    let pem = test_ec_private_key();
    let coinbase = faked().with(ACCOUNTS, wallets(vec![]));

    CoinbaseClient::new(KEY_NAME, pem.clone()).accounts(None, 1).await?;

    let body: String = pem.lines().filter(|line| !line.starts_with("-----")).collect();
    let pair = EcdsaKeyPair::from_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &STANDARD.decode(body).expect("base64"),
        &SystemRandom::new(),
    )
    .expect("the key");
    let public = UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, pair.public_key().as_ref().to_vec());
    let sent = coinbase.sent();
    assert_eq!(
        sent[0].url(),
        "https://api.coinbase.com/api/v3/brokerage/accounts?limit=1"
    );
    let (header, claims, verified) =
        decoded_jwt(&sent[0], |message, signature| public.verify(message, signature).is_ok());
    assert!(verified);
    assert_eq!(header["typ"], "JWT");
    assert_eq!(header["alg"], "ES256");
    assert_eq!(header["kid"], KEY_NAME);
    assert_eq!(header["nonce"].as_str().map(str::len), Some(32));
    assert_eq!(claims["sub"], KEY_NAME);
    assert_eq!(claims["iss"], "cdp");
    assert_eq!(claims["uri"], "GET api.coinbase.com/api/v3/brokerage/accounts");
    assert_eq!(claims["exp"].as_i64(), claims["nbf"].as_i64().map(|nbf| nbf + 120));

    Ok(())
}

/// A throwaway P-256 key as Coinbase hands one out (SEC1, naming its curve), and its public point.
const SEC1_KEY: &str = "-----BEGIN EC PRIVATE KEY-----
MHcCAQEEIBfdoV0wDyBOBgeja+sDkUYmdsfkkRYXCfwvFoLYbrBRoAoGCCqGSM49
AwEHoUQDQgAE/XY51yyigvj4b0qvE8uLIuDb/YKAjE+xGphr1F9eDH3nkyBaUAmR
6QPaF6d55K3nqN5CzjGxRmfY7dW997eN9w==
-----END EC PRIVATE KEY-----
";
const SEC1_PUBLIC: &str = "04fd7639d72ca282f8f86f4aaf13cb8b22e0dbfd82808c4fb11a986bd45f5e0c7de793205a500991e903da17a779e4ade7a8de42ce31b14667d8edd5bdf7b78df7";

#[laravel::test]
async fn reads_a_sec1_key_with_crlf_and_text_around_it(_app: Application) -> laravel::Result<()> {
    let pem = format!("My key:\r\n{}thanks", SEC1_KEY.replace('\n', "\r\n"));
    let coinbase = faked().with(ACCOUNTS, wallets(vec![]));

    CoinbaseClient::new(KEY_NAME, pem).accounts(None, 1).await?;

    let public = UnparsedPublicKey::new(
        &signature::ECDSA_P256_SHA256_FIXED,
        hex::decode(SEC1_PUBLIC).expect("hex"),
    );
    let (_, _, verified) = decoded_jwt(&coinbase.sent()[0], |message, signature| {
        public.verify(message, signature).is_ok()
    });
    assert!(verified);

    Ok(())
}

#[laravel::test]
async fn signs_with_eddsa_for_a_uuid_key(_app: Application) -> laravel::Result<()> {
    let seed = [7_u8; 32];
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).expect("the key");
    let secret = STANDARD.encode([&seed[..], pair.public_key().as_ref()].concat());
    let key_name = "0f8e1e52-7c1a-4b47-9a51-5f0a7c1e2d3b";
    let coinbase = faked().with(ACCOUNTS, wallets(vec![]));

    CoinbaseClient::new(key_name, secret).accounts(None, 1).await?;

    let public = UnparsedPublicKey::new(&signature::ED25519, pair.public_key().as_ref().to_vec());
    let (header, claims, verified) = decoded_jwt(&coinbase.sent()[0], |message, signature| {
        public.verify(message, signature).is_ok()
    });
    assert!(verified);
    assert_eq!(header["alg"], "EdDSA");
    assert_eq!(claims["sub"], key_name);

    Ok(())
}

#[laravel::test]
async fn refuses_to_sign_with_a_key_openssl_cannot_read(_app: Application) -> laravel::Result<()> {
    let coinbase = faked();
    let unreadable = "-----BEGIN EC PRIVATE KEY-----\nFAKEKEY\n-----END EC PRIVATE KEY-----";

    let error = CoinbaseClient::new(KEY_NAME, unreadable)
        .accounts(None, 1)
        .await
        .expect_err("an unreadable key");
    assert_eq!(error.to_string(), "OpenSSL unable to validate key");
    assert_eq!(error.php_class(), "DomainException");

    let error = CoinbaseClient::new("0f8e1e52-7c1a-4b47-9a51-5f0a7c1e2d3b", unreadable)
        .accounts(None, 1)
        .await
        .expect_err("a secret of the wrong length");
    assert!(
        error
            .to_string()
            .contains("must be SODIUM_CRYPTO_SIGN_SECRETKEYBYTES bytes long")
    );
    coinbase.assert_nothing_sent();

    Ok(())
}

#[test]
fn decodes_base64_the_way_php_does_without_strict() {
    for (input, bytes) in [
        ("QUJD", "ABC"),
        ("QU=JD", "ABC"),
        ("Q$UJD", "ABC"),
        ("QUJ", "AB"),
        ("QQ", "A"),
        ("Q", ""),
        ("QUJD=x", "ABC"),
        ("QU JD", "ABC"),
    ] {
        assert_eq!(coinbase::php_base64_decode(input), bytes.as_bytes(), "{input}");
    }
}

#[laravel::test]
async fn the_sync_job_values_a_coinbase_connection(app: Application) -> laravel::Result<()> {
    let (connection, account) = coinbase_account("EUR").await?;
    let mut connection = connection;
    connection
        .update()
        .api_secret(Some(test_ec_private_key().as_str()))
        .last_synced_at(Some(laravel::now().timestamp() - 1.hours()))
        .await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: laravel::now().date() - 13.months(),
        balance: 1,
        ..
    })
    .await?;
    let _coinbase = faked().with(ACCOUNTS, wallets(vec![wallet("EUR", "12.34")]));

    let job = SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    };
    app.job(job).attempt(1).await.assert_succeeded();

    let today = balances_of(&account).await?.pop().expect("today's balance");
    assert_eq!(today.balance, 1_234);
    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection");
    assert_eq!(connection.status, BankingConnectionStatus::Active);

    Ok(())
}

#[laravel::test]
async fn the_sync_job_fails_a_connection_whose_key_cannot_sign(app: Application) -> laravel::Result<()> {
    let (connection, _) = coinbase_account("EUR").await?;
    let coinbase = faked();

    let job = SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    };
    let error = app
        .job(job)
        .attempt(2)
        .await
        .error()
        .expect("a failed attempt")
        .to_string();

    assert_eq!(error, "OpenSSL unable to validate key");
    coinbase.assert_nothing_sent();
    let log = BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .first()
        .await?
        .expect("the run's log");
    assert_eq!(log.error_message.as_deref(), Some("OpenSSL unable to validate key"));

    Ok(())
}
