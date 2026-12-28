//! The sync job against PHP: the runs the `fixtures/banking-sync-*.json` files made of
//! `SyncBankingConnectionJob` over random Enable Banking, Wise, Indexa Capital, Bitpanda, Kraken,
//! Binance, Coinbase and Interactive Brokers connections (and, for Binance, of the historical job
//! its first sync queues), made again here from the same rows with the provider giving the
//! same replies, comparing how each run ended, what it sent to the provider, and the connection,
//! sync logs, accounts, mails and daily digests it left behind (for Wise, every transaction too). A
//! run that ended the job is followed by its `failed()` hook, as the worker does. No provider is
//! reached.
//!
//! Two differences are PHP's own and left out of the comparison: how long a run took (only whether
//! it was timed), and the message and class of a job killed from outside (a timeout PHP's worker
//! raises and names, which the framework's own `JobTimedOut` stands for here).

use crate::support;
use std::collections::HashMap;

use crate::support::provider_replay::{
    closes_days_unlike_the_recording, compared, derived_days, jwt_of, reply, replying, rows, signed, unsigned_url,
    without_nonce,
};
use crate::support::replay;
use app::enums::BankingSyncTrigger;
use app::jobs::banking::{
    SendDailyBankTransactionsSyncedEmailJob, SyncBankingConnectionJob, SyncBinanceHistoricalBalancesJob,
};
use app::mail::banking::BankingConnectionActionRequiredEmail;
use app::models::{Account, BankingConnection};
use app::services::banking::{BankingError, kraken};
use app::support::sleep;
use laravel::event;
use laravel::http::client as http;
use laravel::mail;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const ENABLE_BANKING: &str = include_str!("fixtures/banking-sync-job.json");
const WISE: &str = include_str!("fixtures/banking-sync-wise.json");
const INDEXA_CAPITAL: &str = include_str!("fixtures/banking-sync-indexa.json");
const BITPANDA: &str = include_str!("fixtures/banking-sync-bitpanda.json");
const KRAKEN: &str = include_str!("fixtures/banking-sync-kraken.json");
const BINANCE: &str = include_str!("fixtures/banking-sync-binance.json");
const COINBASE: &str = include_str!("fixtures/banking-sync-coinbase.json");
const INTERACTIVE_BROKERS: &str = include_str!("fixtures/banking-sync-ibkr.json");

/// The Binance and Coinbase endpoint each of the fixture's reply lists answers.
const ENDPOINTS: [(&str, &str); 6] = [
    ("account", "*/api/v3/account*"),
    ("ticker", "*/api/v3/ticker/price*"),
    ("snapshots", "*/sapi/v1/accountSnapshot*"),
    ("accounts", "*/api/v3/brokerage/accounts*"),
    ("books", "*/api/v3/brokerage/best_bid_ask*"),
    ("candles", "*/api/v3/brokerage/products/*/candles*"),
];

/// The provider answering a step: in one order, or (Binance, Coinbase) each endpoint in its own.
fn answering(mut fake: http::HttpFake, answers: &Value) -> http::HttpFake {
    if !answers.is_object() {
        return replying(fake, answers);
    }
    for (endpoint, pattern) in ENDPOINTS {
        if answers.get(endpoint).is_none() {
            continue;
        }
        let replies = answers[endpoint]
            .as_array()
            .into_iter()
            .flatten()
            .fold(http::sequence(), |replies, answer| replies.push(reply(answer)));
        fake = fake.with(
            pattern,
            replies.when_empty(http::response().status(404).json(json!([]))),
        );
    }

    replying(fake, &json!([]))
}

fn app_with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

#[derive(Default)]
struct Tally {
    connections: usize,
    runs: usize,
    outcomes: HashMap<String, usize>,
    statuses: HashMap<String, usize>,
    provider_requests: usize,
    sync_logs: usize,
    mails: usize,
    digests: usize,
    /// Runs whose daily balances weren't compared: see [`closes_days_unlike_the_recording`].
    balances_left_out: usize,
    mismatches: Vec<String>,
}

/// `get_class($e)` of what a run threw, as the sync logs name it.
fn class_of(error: &laravel::Error) -> String {
    error
        .downcast_ref::<BankingError>()
        .map_or("ErrorException", BankingError::stored_class)
        .to_owned()
}

/// The connection, its sync logs and accounts, as the fixture's `$effects` reads them. MySQL's
/// `JSON_ARRAYAGG` keeps no order, so the lists are sorted here.
async fn rows_of(connection_id: Uuid) -> laravel::Result<Value> {
    let id = connection_id;
    let connection = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('status', status, 'error_message', error_message, \
         'rate_limited_until', DATE_FORMAT(rate_limited_until, '%Y-%m-%d %H:%i:%s'), \
         'consecutive_sync_failures', consecutive_sync_failures, 'action_required_reason', action_required_reason, \
         'broken_at', DATE_FORMAT(broken_at, '%Y-%m-%d %H:%i:%s'), \
         'last_synced_at', DATE_FORMAT(last_synced_at, '%Y-%m-%d %H:%i:%s'), \
         'bank_transactions_email_cutoff_at', DATE_FORMAT(bank_transactions_email_cutoff_at, '%Y-%m-%d %H:%i:%s'))) AS CHAR) \
         FROM banking_connections WHERE id = '{id}'"
    ))
    .await?;
    let logs = rows(format!(
        "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'status', status, 'attempt', attempt, \
         'error_message', error_message, 'error_class', error_class, 'timed', duration_ms IS NOT NULL, \
         'metadata', metadata, 'created_at', DATE_FORMAT(created_at, '%Y-%m-%d %H:%i:%s'))) AS CHAR), '[]') \
         FROM banking_sync_logs WHERE banking_connection_id = '{id}'"
    ))
    .await?;
    let accounts = rows(format!(
        "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'external_account_id', external_account_id, \
         'transactions_paginate_before', transactions_paginate_before, \
         'transactions', (SELECT COUNT(*) FROM transactions WHERE account_id = accounts.id), \
         'balances', COALESCE((SELECT JSON_ARRAYAGG(JSON_ARRAY(balance_date, balance, derived = 1)) FROM \
             account_balances WHERE account_id = accounts.id), JSON_ARRAY()))) AS CHAR), '[]') \
         FROM accounts WHERE banking_connection_id = '{id}'"
    ))
    .await?;

    let mut logs = logs;
    logs.sort_by_key(|log| log["id"].as_u64());
    let mut accounts = accounts;
    accounts.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));

    Ok(json!({
        "connection": connection.first().cloned().unwrap_or(Value::Null),
        "sync_logs": logs.into_iter().map(|mut log| {
            log.as_object_mut().map(|log| log.remove("id"));
            log["timed"] = json!(log["timed"] == json!(1) || log["timed"] == json!(true));
            log
        }).collect::<Vec<_>>(),
        "accounts": accounts.into_iter().map(|mut account| {
            if let Some(balances) = account["balances"].as_array_mut() {
                balances.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
                for balance in balances {
                    balance[2] = json!(balance[2] == json!(1) || balance[2] == json!(true));
                }
            }
            account
        }).collect::<Vec<_>>(),
    }))
}

/// A death's message and class are each worker's own: the fixture's are PHP's timeout.
fn without_death_details(effects: &mut Value) {
    for log in effects["sync_logs"].as_array_mut().into_iter().flatten() {
        if log["metadata"]["reason"] == "job_died_outside_handle" {
            log["error_message"] = Value::Null;
            log["error_class"] = Value::Null;
        }
    }
}

/// The transactions of a connection's accounts, as the Wise fixture's `$effects` lists them, in its
/// order: by fingerprint (null last, as `json_encode` sorts it), account, id, description, amount.
async fn transactions_of(connection_id: Uuid) -> laravel::Result<Vec<Value>> {
    let mut transactions = rows(format!(
        "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('account_id', account_id, 'description', description, \
         'original_description', original_description, \
         'transaction_date', DATE_FORMAT(transaction_date, '%Y-%m-%d'), 'amount', amount, \
         'currency_code', currency_code, 'source', source, 'external_transaction_id', external_transaction_id, \
         'dedup_fingerprint', dedup_fingerprint, 'raw_data', CAST(raw_data AS JSON), \
         'deleted', deleted_at IS NOT NULL)) AS CHAR), '[]') FROM transactions WHERE account_id IN \
         (SELECT id FROM accounts WHERE banking_connection_id = '{connection_id}')"
    ))
    .await?;
    for transaction in &mut transactions {
        transaction["deleted"] = json!(transaction["deleted"] == json!(1) || transaction["deleted"] == json!(true));
    }
    transactions.sort_by_cached_key(|transaction| {
        serde_json::to_string(&json!([
            transaction["dedup_fingerprint"],
            transaction["account_id"],
            transaction["external_transaction_id"],
            transaction["description"],
            transaction["amount"],
        ]))
        .unwrap_or_default()
    });

    Ok(transactions)
}

/// The invested amount of every balance of a connection's accounts, by account and day, as the
/// Indexa fixture's `$effects` lists them.
async fn ledger_cursor_of(connection_id: Uuid) -> laravel::Result<Option<String>> {
    let cursor = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(DATE_FORMAT(ledger_synced_until, '%Y-%m-%d %H:%i:%s')) AS CHAR) \
         FROM banking_connections WHERE id = '{connection_id}'"
    ))
    .await?;

    Ok(cursor.first().and_then(Value::as_str).map(ToOwned::to_owned))
}

async fn invested_of(connection_id: Uuid) -> laravel::Result<Vec<Value>> {
    let mut balances = rows(format!(
        "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_ARRAY(account_id, DATE_FORMAT(balance_date, '%Y-%m-%d'), invested_amount)) AS CHAR), '[]') \
         FROM account_balances WHERE account_id IN \
         (SELECT id FROM accounts WHERE banking_connection_id = '{connection_id}')"
    ))
    .await?;
    balances.sort_by_cached_key(|balance| (balance[0].to_string(), balance[1].to_string()));

    Ok(balances)
}

async fn replay_all(app: &Application, fixture: &str) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(fixture)?;
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
    let _events = event::fake().only::<app::events::TransactionCreated>();
    let mails = mail::fake();
    let queued = queue::fake();
    let mut tally = Tally::default();

    for (number, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        let mut sql = vec![json!("DELETE FROM banks")];
        sql.extend(scenario["sql"].as_array().expect("inserts").iter().cloned());
        replay(&json!(sql)).await?;
        // The fixture's ciphertexts are under the APP_KEY it was made with, not this run's.
        for column in ["api_token", "api_secret"] {
            if let Some(plain) = scenario[column].as_str() {
                let encrypted = laravel::crypt::encrypt_string(plain)?;
                let encrypted = encrypted.replace('\'', "''");
                replay(&json!([format!(
                    "UPDATE banking_connections SET {column} = '{encrypted}' WHERE id = '{}'",
                    scenario["connection"].as_str().unwrap_or_default()
                )]))
                .await?;
            }
        }
        tally.connections += 1;
        if let Some(signature) = scenario["signature"].as_str() {
            let secret = scenario["api_secret"].as_str().unwrap_or_default();
            compared(
                &format!("scenario {number} signature"),
                &json!(kraken::sign("/0/private/Balance", 1, "nonce=1", secret)),
                &json!(signature),
                &mut tally.mismatches,
            );
        }
        let connection_id: Uuid = scenario["connection"].as_str().expect("a connection").parse()?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        // Once a run stored the balances PHP's bug got wrong, later runs build on them.
        let mut balances_part = false;

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            tally.runs += 1;
            let run = &step["run"];
            let label = format!("scenario {number}, step {step_number} ({})", run["kind"]);
            // The currency API answers from the fixture's fixed table, apart from the provider.
            let mut fake = http::fake();
            if !fixture["rates"].is_null() {
                fake = fake.with("*currency-api*", fixture["rates"].clone());
            }
            let derived = derived_days(&format!(
                "IN (SELECT id FROM accounts WHERE banking_connection_id = '{connection_id}')"
            ))
            .await?;
            // Every Enable Banking account of the fixture is in euros.
            balances_part |= closes_days_unlike_the_recording(&step["answers"], &derived, "EUR");
            let fake = answering(fake, &step["answers"]);
            let connection = BankingConnection::query()
                .filter(BankingConnection::id.eq(connection_id))
                .first()
                .await?
                .expect("the connection");
            let attempt = u32::try_from(run["attempt"].as_u64().expect("an attempt"))?;
            let job = || SyncBankingConnectionJob {
                banking_connection: connection.clone(),
                full_sync: run["full_sync"] == json!(true),
                trigger: serde_json::from_value::<BankingSyncTrigger>(run["trigger"].clone()).expect("a trigger"),
                psu_headers: None,
            };

            let outcome = if run["kind"] == "historical" {
                let account_id: Uuid = run["account"].as_str().expect("an account").parse()?;
                let account = Account::query()
                    .filter(Account::id.eq(account_id))
                    .first()
                    .await?
                    .expect("the account");
                let job = || SyncBinanceHistoricalBalancesJob {
                    account: account.clone(),
                };
                let result = app.job(job()).attempt(attempt).await;
                let error = result.error();
                if let Some(error) = error
                    && attempt >= 3
                {
                    job().died(error).await?;
                }
                json!({
                    "threw": error.map(class_of),
                    "message": error.map(|error| error
                        .downcast_ref::<BankingError>()
                        .map_or_else(|| error.to_string(), ToString::to_string)),
                })
            } else if run["kind"] == "death" {
                job().died(&laravel::Error::msg("the job timed out"), attempt).await?;
                json!({ "threw": null, "failed_itself": false })
            } else {
                let result = app.job(job()).attempt(attempt).await;
                let failed_itself = format!("{result:?}").contains("retry: false");
                let threw = result.error().map(class_of);
                if let Some(error) = result.error()
                    && (failed_itself || attempt >= 2)
                {
                    job().died(error, attempt).await?;
                }
                json!({ "threw": threw, "failed_itself": failed_itself })
            };
            *tally
                .outcomes
                .entry(outcome["threw"].as_str().unwrap_or("returned").to_owned())
                .or_default() += 1;
            compared(
                &format!("{label} outcome"),
                &outcome,
                &step["outcome"],
                &mut tally.mismatches,
            );

            // The API-key providers' fixtures record the credential header each request carried too.
            let headers: Vec<String> = step["sent"][0]
                .as_object()
                .into_iter()
                .flat_map(|sent| sent.keys())
                .filter(|key| !matches!(key.as_str(), "method" | "url"))
                .cloned()
                .collect();
            let requests: Vec<Value> = fake
                .sent()
                .iter()
                .filter(|request| !request.url().contains("currency-api"))
                .map(|request| {
                    let mut sent = json!({ "method": request.method().as_str(), "url": unsigned_url(request.url()) });
                    for header in &headers {
                        sent[header] = match header.as_str() {
                            "body" => json!(without_nonce(request.body())),
                            "signed" => signed(request, scenario["api_secret"].as_str().unwrap_or_default()),
                            "jwt" => jwt_of(request, &scenario["public_key"]),
                            header => json!(request.header(header)),
                        };
                    }
                    sent
                })
                .collect();
            tally.provider_requests += requests.len();
            compared(
                &format!("{label} sent"),
                &json!(requests),
                &step["sent"],
                &mut tally.mismatches,
            );

            let mut effects = rows_of(connection_id).await?;
            if step["effects"].get("transactions").is_some() {
                effects["transactions"] = json!(transactions_of(connection_id).await?);
            }
            if step["effects"]["connection"].get("ledger_synced_until").is_some() {
                effects["connection"]["ledger_synced_until"] = json!(ledger_cursor_of(connection_id).await?);
            }
            if step["effects"].get("invested").is_some() {
                effects["invested"] = json!(invested_of(connection_id).await?);
            }
            effects["mails"] = mails
                .queued::<BankingConnectionActionRequiredEmail>()
                .into_iter()
                .filter(|mail| mail.mailable().banking_connection.id == connection_id)
                .map(|mail| {
                    json!([
                        "BankingConnectionActionRequiredEmail",
                        mail.to()[0].email(),
                        mail.mailable().banking_connection.status,
                        mail.mailable().reason,
                    ])
                })
                .collect();
            if step["effects"].get("historical_jobs").is_some() {
                let accounts: Vec<&str> = effects["accounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|account| account["id"].as_str())
                    .collect();
                effects["historical_jobs"] = queued
                    .pushed::<SyncBinanceHistoricalBalancesJob>()
                    .iter()
                    .filter(|job| accounts.contains(&job.account.id.to_string().as_str()))
                    .map(|job| json!([job.account.id, job.delay().as_secs()]))
                    .collect();
            }
            effects["digests"] = queued
                .pushed::<SendDailyBankTransactionsSyncedEmailJob>()
                .iter()
                .filter(|job| job.user.id == user_id)
                .map(|job| json!(job.report_date))
                .collect();

            let mut expected = step["effects"].clone();
            without_death_details(&mut effects);
            without_death_details(&mut expected);
            if balances_part {
                tally.balances_left_out += 1;
                for account in [&mut effects, &mut expected]
                    .into_iter()
                    .flat_map(|effects| effects["accounts"].as_array_mut().into_iter().flatten())
                {
                    account["balances"] = Value::Null;
                }
            }
            compared(&format!("{label} effects"), &effects, &expected, &mut tally.mismatches);

            if step_number + 1 == scenario["steps"].as_array().map_or(0, Vec::len) {
                let status = expected["connection"]["status"].as_str().unwrap_or("none").to_owned();
                *tally.statuses.entry(status).or_default() += 1;
                tally.sync_logs += expected["sync_logs"].as_array().map_or(0, Vec::len);
                tally.mails += expected["mails"].as_array().map_or(0, Vec::len);
                tally.digests += expected["digests"].as_array().map_or(0, Vec::len);
            }
        }
    }

    Ok(tally)
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_connections_matches_the_recording(app: Application) -> laravel::Result<()> {
    assert_matches_recording(&app, ENABLE_BANKING).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_indexa_capital_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    assert_matches_recording(&app, INDEXA_CAPITAL).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_bitpanda_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    // Bitpanda's 429s are retried after 10, 30 and 60 seconds; PHP's fixture skips them too.
    let _pauses = sleep::fake();
    assert_matches_recording(&app, BITPANDA).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_kraken_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    // Kraken's 429s, sent or listed in a 200, are retried after 10, 30 and 60 seconds; PHP's
    // fixture skips them too.
    let _pauses = sleep::fake();
    assert_matches_recording(&app, KRAKEN).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_binance_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    // Binance's 429s are retried after 10, 30 and 60 seconds, and its sync pauses a second between
    // calls; PHP's fixture skips them too.
    let _pauses = sleep::fake();
    assert_matches_recording(&app, BINANCE).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_coinbase_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    // Coinbase's 429s are retried after 10, 30 and 60 seconds; PHP's fixture skips them too.
    let _pauses = sleep::fake();
    assert_matches_recording(&app, COINBASE).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_interactive_brokers_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    // PHP fakes `Sleep` too: IB's polls follow each other at once.
    let _pauses = sleep::fake();
    assert_matches_recording(&app, INTERACTIVE_BROKERS).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn running_the_sync_job_on_random_wise_connections_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    assert_matches_recording(&app, WISE).await
}

async fn assert_matches_recording(app: &Application, fixture: &str) -> laravel::Result<()> {
    let tally = replay_all(app, fixture).await?;

    assert!(
        tally.connections >= 100,
        "only {} connections compared",
        tally.connections
    );
    assert!(
        tally.balances_left_out * 2 <= tally.runs,
        "balances left out of {} of {} runs",
        tally.balances_left_out,
        tally.runs
    );
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches over {} runs:\n{}",
        tally.mismatches.len(),
        tally.runs,
        tally.mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    eprintln!(
        "{} connections, {} runs, outcomes {:?}, final statuses {:?}, {} provider requests, {} sync logs, \
         {} mails, {} daily digests, balances left out of {} runs: 0 mismatches",
        tally.connections,
        tally.runs,
        tally.outcomes,
        tally.statuses,
        tally.provider_requests,
        tally.sync_logs,
        tally.mails,
        tally.digests,
        tally.balances_left_out
    );

    Ok(())
}
