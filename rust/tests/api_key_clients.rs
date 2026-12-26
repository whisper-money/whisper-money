//! What the banking providers share, one by one: how the API-key clients classify a failure
//! (`BankingClientTransientErrorTest.php`), which provider a connection syncs through
//! (`BankingConnectionSyncerFactoryTest.php`) and that an account without an external id is left
//! alone (`BalanceSyncSkipsUnlinkedAccountTest.php`). Every provider is faked: no test reaches one.

use crate::support;
use crate::support::logs::Logs;
use app::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, User};
use app::services::banking::binance::{self, BinanceClient};
use app::services::banking::bitpanda::{self, BitpandaClient};
use app::services::banking::coinbase::{self, CoinbaseClient};
use app::services::banking::indexa_capital::{self, IndexaCapitalClient};
use app::services::banking::interactive_brokers::{self, FlexStatement};
use app::services::banking::kraken::KrakenClient;
use app::services::banking::wise::{self, WiseClient};
use app::services::banking::{BankingError, TransientFailure};
use app::services::currency_api::CurrencyApi;
use app::support::sleep;
use laravel::http::client as http;
use laravel::mail;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;
use tracing::Level;

/// The clients that share the transport handling, with the name a person reads in its messages.
/// Wise and Interactive Brokers have their own tests.
const API_KEY_CLIENTS: [(BankingProvider, &str, &str); 5] = [
    (BankingProvider::Binance, "binance", "Binance"),
    (BankingProvider::Coinbase, "coinbase", "Coinbase"),
    (BankingProvider::Bitpanda, "bitpanda", "Bitpanda"),
    (BankingProvider::Kraken, "kraken", "Kraken"),
    (BankingProvider::IndexaCapital, "indexacapital", "Indexa Capital"),
];

fn coinbase_client() -> CoinbaseClient {
    CoinbaseClient::new("organizations/org/apiKeys/key", support::test_ec_private_key())
}

/// One request through a provider's client, which is expected to fail.
async fn failure_of(provider: BankingProvider) -> BankingError {
    let result = match provider {
        BankingProvider::Binance => BinanceClient::new("api-key", "api-secret").account().await,
        BankingProvider::Coinbase => coinbase_client().accounts(None, 250).await,
        BankingProvider::Bitpanda => BitpandaClient::new("api-key").crypto_wallets().await,
        BankingProvider::Kraken => KrakenClient::new("api-key", "YXBpLXNlY3JldA==").balance().await,
        BankingProvider::IndexaCapital => IndexaCapitalClient::new("api-token").user().await,
        _ => unreachable!("not one of the clients that share the transport handling"),
    };

    result.expect_err("the request fails")
}

fn transient(error: BankingError) -> TransientFailure {
    match error {
        BankingError::Transient(failure) => failure,
        error => panic!("expected a transient failure, got {error:?}"),
    }
}

#[laravel::test]
async fn an_api_key_providers_timeout_is_transient(_app: Application) {
    let _pauses = sleep::fake();
    for (provider, value, label) in API_KEY_CLIENTS {
        let _http = http::fake().with("*", http::failed_connection());

        let failure = transient(failure_of(provider).await);

        assert_eq!(failure.provider.as_deref(), Some(value));
        assert_eq!(failure.status_code, None, "{label}");
        assert!(failure.message.starts_with(label), "{}", failure.message);
    }
}

#[laravel::test]
async fn an_api_key_providers_500_is_transient_and_logged_as_a_warning(_app: Application) {
    let _pauses = sleep::fake();
    for (provider, value, label) in API_KEY_CLIENTS {
        let _http = http::fake().with("*", http::response().status(500).json(json!({ "error": "oops" })));
        let logs = Logs::capture();

        let failure = transient(failure_of(provider).await);

        assert_eq!(failure.provider.as_deref(), Some(value));
        assert_eq!(failure.status_code, Some(500), "{label}");
        assert!(failure.message.starts_with(label), "{}", failure.message);
        assert!(failure.response.is_some(), "{label}");
        assert!(logs.reported().is_empty(), "{label}: {:?}", logs.reported());
        assert!(
            logs.at(Level::WARN)
                .iter()
                .any(|line| line.field("message") == Some(format!("{label} API error").as_str())),
            "{label}: {:?}",
            logs.at(Level::WARN)
        );
    }
}

#[laravel::test]
async fn an_api_key_providers_auth_and_rate_limit_responses_stay_raw(_app: Application) {
    let _pauses = sleep::fake();
    for (provider, _, label) in API_KEY_CLIENTS {
        for status in [401, 403, 429] {
            let _http = http::fake().with("*", http::response().status(status).json(json!({ "error": "nope" })));

            let failure = failure_of(provider).await;

            assert!(
                matches!(failure, BankingError::Http(_)),
                "{label} {status}: {failure:?}"
            );
            assert_eq!(
                failure.response().map(|response| response.status().as_u16()),
                Some(status),
                "{label}"
            );
        }
    }
}

const PROVIDERS: [BankingProvider; 8] = [
    BankingProvider::IndexaCapital,
    BankingProvider::Binance,
    BankingProvider::Bitpanda,
    BankingProvider::Kraken,
    BankingProvider::Coinbase,
    BankingProvider::InteractiveBrokers,
    BankingProvider::Wise,
    BankingProvider::EnableBanking,
];

/// The API only this provider's sync calls. A provider added to the enum doesn't compile until it
/// has one: add it to [`PROVIDERS`] too.
const fn api_of(provider: BankingProvider) -> &'static str {
    match provider {
        BankingProvider::IndexaCapital => "https://api.indexacapital.com/",
        BankingProvider::Binance => "https://api.binance.com/",
        BankingProvider::Bitpanda => "https://api.bitpanda.com/",
        BankingProvider::Kraken => "https://api.kraken.com/",
        BankingProvider::Coinbase => "https://api.coinbase.com/",
        BankingProvider::InteractiveBrokers => "https://ndcdyn.interactivebrokers.com/",
        BankingProvider::Wise => "https://api.wise.com/",
        BankingProvider::EnableBanking => "https://api.enablebanking.com/",
    }
}

fn with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

/// A connection of `provider` with one account of the shape its sync keys.
async fn connection_through(provider: BankingProvider) -> laravel::Result<BankingConnection> {
    let user = User::factory().onboarded().create().await?;
    let mut connection = match provider {
        BankingProvider::EnableBanking => create!(BankingConnection::factory() { user_id: user.id }).await?,
        provider => create!(BankingConnection::factory().api_key_provider(provider) { user_id: user.id }).await?,
    };
    // The factory's Coinbase key can't sign.
    if provider == BankingProvider::Coinbase {
        update!(connection {
            api_secret: Some(support::test_ec_private_key())
        })
        .await?;
    }
    create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("36875276:EUR".to_owned()),
        currency_code: "EUR",
    })
    .await?;

    Ok(connection)
}

fn scheduled(connection: &BankingConnection) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    }
}

#[laravel::test(app = with_enable_banking)]
async fn every_provider_syncs_through_its_own_api(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    for provider in PROVIDERS {
        let connection = connection_through(provider).await?;
        // Down for everyone: whom the sync asked is what tells the syncers apart.
        let api = http::fake().with("*", http::response().status(500).body(""));

        app.job(scheduled(&connection)).await;

        let asked: Vec<String> = api.sent().iter().map(|request| request.url().to_string()).collect();
        assert!(!asked.is_empty(), "{provider:?} asked nobody");
        assert!(
            asked.iter().all(|url| url.starts_with(api_of(provider))),
            "{provider:?}: {asked:?}"
        );
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn only_consent_based_providers_expire(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let _mails = mail::fake();
    for provider in PROVIDERS {
        let mut connection = connection_through(provider).await?;
        update!(connection {
            valid_until: Some(laravel::now().timestamp() - 24.hours())
        })
        .await?;
        let api = http::fake().with("*", http::response().status(500).body(""));

        app.job(scheduled(&connection)).await;

        let expires = provider == BankingProvider::EnableBanking;
        let status = BankingConnection::query()
            .filter(BankingConnection::id.eq(connection.id))
            .first()
            .await?
            .expect("the connection")
            .status;
        assert_eq!(
            status == BankingConnectionStatus::Expired,
            expires,
            "{provider:?}: {status:?}"
        );
        assert_eq!(api.sent().is_empty(), expires, "{provider:?}");
    }

    Ok(())
}

#[laravel::test]
async fn every_balance_sync_skips_an_account_without_an_external_id(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: None::<String>,
        currency_code: "EUR",
    })
    .await?;
    let api = http::fake();
    let mut rates = CurrencyApi::default();

    binance::sync_account(&account, &BinanceClient::new("key", "secret"), &mut rates, true).await?;
    bitpanda::sync_account(&account, &BitpandaClient::new("key"), &mut rates).await?;
    coinbase::sync_account(&account, &coinbase_client(), &mut rates, true, true).await?;
    indexa_capital::sync_balances(&account, &IndexaCapitalClient::new("token"), true, &mut rates).await?;
    interactive_brokers::sync_balances(&account, &FlexStatement::default(), true).await?;
    wise::sync_balance(&account, &WiseClient::new("test-token")).await?;

    api.assert_nothing_sent();
    let balances = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .get()
        .await?;
    assert!(balances.is_empty());

    Ok(())
}
