//! The round of syncs opening the app starts, for the connections that don't go through Enable
//! Banking: brokers, exchanges and Wise. Every provider is faked.

use app::enums::{AccountType, BankingConnectionStatus, BankingProvider, BankingSyncLogStatus};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, BankingSyncLog, User};
use app::support::sleep;
use laravel::http::client::{self as http, HttpFake};
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{mail, task};
use serde_json::{Value, json};

use crate::support;

const API_KEY_PROVIDERS: [BankingProvider; 7] = [
    BankingProvider::Wise,
    BankingProvider::IndexaCapital,
    BankingProvider::Binance,
    BankingProvider::Bitpanda,
    BankingProvider::Coinbase,
    BankingProvider::Kraken,
    BankingProvider::InteractiveBrokers,
];

const EXTERNAL_ID: &str = "36875276:EUR";

fn with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

async fn user() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR" }).await
}

/// A connection of `user` worth a sync, with one account that was worth 100 euros yesterday.
async fn connection(user: &User, provider: BankingProvider) -> laravel::Result<(BankingConnection, Account)> {
    let factory = match provider {
        BankingProvider::EnableBanking => BankingConnection::factory(),
        provider => BankingConnection::factory().api_key_provider(provider),
    };
    let mut connection = factory.create().await?;
    update!(connection {
        user_id: user.id,
        last_synced_at: Some(laravel::now().timestamp() - 180.minutes()),
    })
    .await?;
    // The factory's Coinbase key can't sign.
    if provider == BankingProvider::Coinbase {
        update!(connection {
            api_secret: Some(support::test_ec_private_key())
        })
        .await?;
    }
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
        banking_connection_id: Some(connection.id),
        external_account_id: Some(EXTERNAL_ID.to_owned()),
    })
    .await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: laravel::now().date().yesterday()?,
        balance: 10_000,
    })
    .await?;

    Ok((connection, account))
}

async fn fresh(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first_or_fail()
        .await
}

async fn status(app: &Application, user: &User) -> Value {
    app.get("/open-banking/app-open-sync/status")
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

    pushed.iter().map(|job| (**job).clone()).collect()
}

/// Every provider's API, each with 72.50 euros in the account, or with nothing to say of it. Wise
/// has a card payment of today too, and so does the bank.
fn providers(bank: &str, has_balance: bool) -> HttpFake {
    let some = |value: Value| if has_balance { json!([value]) } else { json!([]) };
    let today = laravel::now().date();
    let nav = if has_balance {
        format!(
            r#"<FlexStatement accountId="{EXTERNAL_ID}"><EquitySummaryInBase><EquitySummaryByReportDateInBase reportDate="{}" cash="0" total="72.50" /></EquitySummaryInBase></FlexStatement>"#,
            today.strftime("%Y%m%d")
        )
    } else {
        String::new()
    };

    http::fake()
        .prevent_stray_requests()
        .with(
            "api.wise.com/v2/borderless-accounts*",
            json!([{ "balances": some(json!({ "currency": "EUR", "amount": { "value": 72.5 } })) }]),
        )
        .with(
            "api.wise.com/v1/profiles/*/activities*",
            json!({ "cursor": null, "activities": [{
                "id": "activity-1", "type": "CARD_PAYMENT", "title": "Bakery",
                "primaryAmount": "<negative>10.00 EUR</negative>", "secondaryAmount": "",
                "createdOn": laravel::now().timestamp().to_string(),
            }] }),
        )
        .with(
            "api.indexacapital.com/accounts/*/performance",
            json!({ "portfolios": some(json!({ "date": today.to_string(), "total_amount": 72.5 })) }),
        )
        .with("api.binance.com/sapi/v1/accountSnapshot*", json!({ "snapshotVos": [] }))
        .with("api.binance.com/api/v3/ticker/price", json!([]))
        .with(
            "api.binance.com/api/v3/account*",
            json!({ "balances": some(json!({ "asset": "EUR", "free": "72.50", "locked": "0" })) }),
        )
        .with(
            "api.bitpanda.com/v1/fiatwallets/transactions*",
            json!({ "data": [], "meta": { "next_cursor": null }, "links": [] }),
        )
        .with("api.bitpanda.com/v1/ticker", json!({}))
        .with("api.bitpanda.com/v1/wallets", json!({ "data": [] }))
        .with(
            "api.bitpanda.com/v1/fiatwallets",
            json!({ "data": [{ "attributes": { "fiat_symbol": "EUR", "balance": "72.50" } }] }),
        )
        .with(
            "api.coinbase.com/api/v3/brokerage/accounts*",
            json!({ "has_next": false, "cursor": "", "accounts": some(json!({
                "currency": "EUR", "available_balance": { "value": "72.50" }, "hold": { "value": "0" },
            })) }),
        )
        .with("api.kraken.com/0/public/Ticker", json!({ "error": [], "result": {} }))
        .with(
            "api.kraken.com/0/private/Balance",
            json!({ "error": [], "result": { "ZEUR": "72.50" } }),
        )
        .with(
            "api.kraken.com/0/private/Ledgers",
            json!({ "error": [], "result": { "ledger": {}, "count": 0 } }),
        )
        .with(
            "*SendRequest*",
            "<FlexStatementResponse><Status>Success</Status><ReferenceCode>999</ReferenceCode></FlexStatementResponse>",
        )
        .with(
            "*GetStatement*",
            format!("<FlexQueryResponse><FlexStatements>{nav}</FlexStatements></FlexQueryResponse>"),
        )
        .with(
            "api.enablebanking.com/aspsps*",
            json!({ "aspsps": [{ "name": bank, "country": "ES", "required_psu_headers": [] }] }),
        )
        .with(
            "api.enablebanking.com/accounts/*/balances",
            json!({ "balances": [{
                "balance_type": "CLBD", "balance_amount": { "amount": "72.50", "currency": "EUR" },
            }] }),
        )
        .with(
            "api.enablebanking.com/accounts/*/transactions*",
            json!({ "continuation_key": null, "transactions": [{
                "transaction_id": "tx-1", "status": "BOOK", "credit_debit_indicator": "DBIT",
                "transaction_amount": { "amount": "5.50", "currency": "EUR" },
                "booking_date": today.to_string(), "remittance_information": ["Grocer"],
            }] }),
        )
}

/// A provider that answers everything with `status`.
fn refusing(status: u16) -> HttpFake {
    http::fake().with("*", http::response().status(status).json(json!({ "error": "nope" })))
}

/// The round of a user whose only connection goes through `provider`, and its job.
async fn round_of(
    app: &Application,
    provider: BankingProvider,
) -> laravel::Result<(User, BankingConnection, SyncBankingConnectionJob)> {
    let queue = queue::fake();
    let user = user().await?;
    let (connection, _) = connection(&user, provider).await?;
    assert_eq!(status(app, &user).await["state"], "running", "{provider:?}");
    let job = queued(&queue, 1).await.remove(0);

    Ok((user, connection, job))
}

#[laravel::test(app = with_enable_banking)]
async fn a_round_asks_every_provider_and_shows_the_balances_and_transactions_they_gave(
    app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let queue = queue::fake();
    let user = user().await?;
    let (mut bank, bank_account) = connection(&user, BankingProvider::EnableBanking).await?;
    update!(bank { aspsp_country: "ES" }).await?;
    let mut wise_account = None;
    for provider in API_KEY_PROVIDERS {
        let (_, account) = connection(&user, provider).await?;
        if provider == BankingProvider::Wise {
            wise_account = Some(account);
        }
    }

    let running = status(&app, &user).await;
    assert_eq!(running["banks"].as_array().map(Vec::len), Some(8));
    let jobs = queued(&queue, 8).await;
    let api = providers(&bank.aspsp_name, true);
    for job in jobs {
        let provider = job.banking_connection.provider;
        assert_eq!(
            job.psu_headers.is_some(),
            provider == BankingProvider::EnableBanking,
            "{provider:?}: the user's headers are only the banks' business"
        );
        app.job(job).await.assert_succeeded();
    }
    assert!(
        api.sent()
            .iter()
            .filter(|request| !request.url().contains("enablebanking"))
            .all(|request| request.header("Psu-Ip-Address").is_none() && request.header("Psu-User-Agent").is_none())
    );

    let finished = status(&app, &user).await;
    assert_eq!(finished["state"], "finished");
    for bank in finished["banks"].as_array().expect("banks") {
        let name = &bank["name"];
        assert_eq!(bank["state"], "done", "{name}");
        assert_eq!(bank["accounts"][0]["balance_before"], 10_000, "{name}");
        assert_eq!(bank["accounts"][0]["balance_after"], 7_250, "{name}");
    }
    let with_transactions = |bank: &&Value| bank["brings_transactions"] == true && bank["new_transactions"] == 1;
    let banks = finished["banks"].as_array().expect("banks");
    assert_eq!(banks.iter().filter(with_transactions).count(), 2);

    let new = &finished["transactions"];
    assert_eq!(new["count"], 2);
    let mut descriptions: Vec<_> = new["newest"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["description"].as_str())
        .collect();
    descriptions.sort_unstable();
    assert_eq!(descriptions, ["Bakery", "Grocer"]);
    let url = new["url"].as_str().expect("a link");
    for account in [bank_account, wise_account.expect("Wise's")] {
        assert!(url.contains(&account.id.to_string()), "{url}");
    }

    Ok(())
}

#[laravel::test]
async fn a_balance_the_provider_did_not_give_is_not_shown_as_updated(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    for provider in API_KEY_PROVIDERS {
        let (user, connection, job) = round_of(&app, provider).await?;
        // These two always have a total to give, so it is the account that can't be asked about.
        if matches!(provider, BankingProvider::Bitpanda | BankingProvider::Kraken) {
            let mut account = Account::query()
                .filter(Account::banking_connection_id.eq(connection.id))
                .first_or_fail()
                .await?;
            update!(account {
                external_account_id: None::<String>
            })
            .await?;
        }
        let _api = providers("Bank", false);

        app.job(job).await.assert_succeeded();

        let finished = status(&app, &user).await;
        assert_eq!(finished["banks"][0]["state"], "done", "{provider:?}");
        assert_eq!(
            finished["banks"][0]["accounts"][0]["balance_after"],
            Value::Null,
            "{provider:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_failure_is_only_recorded(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    for provider in API_KEY_PROVIDERS {
        for answer in [400, 503] {
            let (user, mut connection, mut job) = round_of(&app, provider).await?;
            update!(connection {
                consecutive_sync_failures: 2
            })
            .await?;
            job.banking_connection = fresh(&connection).await?;
            let before = json!(fresh(&connection).await?);
            let _api = refusing(answer);

            app.job(job.clone()).await.assert_succeeded();

            let case = format!("{provider:?} {answer}");
            assert_eq!(json!(fresh(&connection).await?), before, "{case}");
            let logs = BankingSyncLog::query()
                .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
                .get()
                .await?;
            assert_eq!(logs.len(), 1, "{case}");
            assert_eq!(logs[0].status, BankingSyncLogStatus::Failed, "{case}");
            let finished = status(&app, &user).await;
            assert_eq!(finished["state"], "finished", "{case}");
            assert_eq!(finished["banks"][0]["state"], "no_answer", "{case}");

            job.died(&laravel::Error::msg("the job timed out"), 1).await?;
            assert_eq!(json!(fresh(&connection).await?), before, "{case}: a run that died");
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_rate_limit_backs_the_connection_off_the_next_rounds(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    for provider in API_KEY_PROVIDERS {
        let (user, connection, job) = round_of(&app, provider).await?;
        {
            let api = refusing(429);
            app.job(job.clone()).await.assert_succeeded();
            assert_eq!(api.sent().len(), 1, "{provider:?}: it is not waited out");
        }

        let parked = fresh(&connection).await?;
        assert!(parked.is_rate_limited(), "{provider:?}");
        assert_eq!(parked.status, BankingConnectionStatus::Active, "{provider:?}");
        assert_eq!(parked.consecutive_sync_failures, 0, "{provider:?}");
        assert_eq!(status(&app, &user).await["banks"][0]["state"], "no_answer");

        // One that was already queued when the backoff was recorded.
        let api = refusing(500);
        app.job(SyncBankingConnectionJob {
            banking_connection: parked,
            ..job
        })
        .await
        .assert_succeeded();
        api.assert_nothing_sent();

        let queue = queue::fake();
        app.travel(31.minutes());
        assert_eq!(
            status(&app, &user).await["state"],
            "none",
            "{provider:?}: still backed off"
        );
        queue.assert_nothing_pushed();
        app.travel(31.minutes());
        assert_eq!(status(&app, &user).await["state"], "running", "{provider:?}: over");
        queued(&queue, 1).await;
    }

    Ok(())
}

#[laravel::test]
async fn a_rate_limit_on_the_prices_does_not_write_a_balance_short_of_them(app: Application) -> laravel::Result<()> {
    let (_, connection, job) = round_of(&app, BankingProvider::Coinbase).await?;
    let limited = || http::response().status(429).json(json!({ "error": "slow down" }));
    let _api = http::fake()
        .prevent_stray_requests()
        .with(
            "api.coinbase.com/api/v3/brokerage/accounts*",
            json!({ "has_next": false, "cursor": "", "accounts": [
                { "currency": "BTC", "available_balance": { "value": "1" }, "hold": { "value": "0" } },
            ] }),
        )
        .with("api.coinbase.com/api/v3/brokerage/products/*", limited())
        .with("api.coinbase.com/api/v3/brokerage/best_bid_ask*", limited());

    app.job(job).await.assert_succeeded();

    assert!(fresh(&connection).await?.is_rate_limited());
    let today = AccountBalance::query()
        .filter(AccountBalance::balance_date.eq(laravel::now().date()))
        .exists()
        .await?;
    assert!(!today);

    Ok(())
}

#[laravel::test]
async fn a_refused_credential_hands_the_connection_to_the_user(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    let _mails = mail::fake();
    for provider in API_KEY_PROVIDERS {
        let (user, connection, job) = round_of(&app, provider).await?;
        let _api = refusing(401);

        app.job(job).await.assert_failed();

        assert!(fresh(&connection).await?.requires_user_action(), "{provider:?}");
        let finished = status(&app, &user).await;
        assert_eq!(finished["state"], "finished", "{provider:?}");
        assert_eq!(finished["banks"][0]["state"], "needs_user", "{provider:?}");
        assert_eq!(finished["banks"][0]["user_action"], "update_credentials");
    }

    Ok(())
}

#[laravel::test]
async fn an_install_without_enable_banking_still_syncs_the_others(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = user().await?;
    connection(&user, BankingProvider::EnableBanking).await?;
    let (broker, _) = connection(&user, BankingProvider::IndexaCapital).await?;

    let running = status(&app, &user).await;

    assert_eq!(running["banks"].as_array().map(Vec::len), Some(1));
    assert_eq!(queued(&queue, 1).await[0].banking_connection.id, broker.id);

    Ok(())
}
