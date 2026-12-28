//! The sync engine against PHP: the steps `fixtures/banking-sync.json` took for random
//! accounts (importing transactions, storing the bank's balance, walking the daily balances back),
//! taken again here from the same rows with Enable Banking giving the same replies, comparing what
//! each step returned or how it failed, what it sent to the provider, the `TransactionCreated`
//! events it dispatched and the account's rows afterwards. No provider is reached.

use crate::support;
use std::collections::HashMap;

use crate::support::provider_replay::{closes_days_unlike_the_recording, compared, derived_days, fake_replying, rows};
use crate::support::replay;
use app::events::TransactionCreated;
use app::models::Account;
use app::services::banking::BankingError;
use app::services::banking::balance_sync;
use app::services::banking::enable_banking::EnableBankingProvider;
use app::services::banking::transaction_sync::{self, SyncWindow};
use laravel::event;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/banking-sync.json");

#[derive(Default)]
struct Tally {
    accounts: usize,
    steps: HashMap<String, usize>,
    outcomes: HashMap<String, usize>,
    provider_requests: usize,
    events: usize,
    /// Steps whose balances weren't compared: see [`closes_days_unlike_the_recording`].
    balances_left_out: usize,
    mismatches: Vec<String>,
}

/// How a step failed, by the kind the sync job tells apart: the fixture's `$failure`.
fn failure(error: &laravel::Error) -> String {
    match error.downcast_ref::<BankingError>() {
        Some(BankingError::WrongPeriod(_)) => "wrong_period".to_owned(),
        Some(BankingError::Transient(_)) => "transient".to_owned(),
        Some(BankingError::ExpiredSession(_)) => "expired".to_owned(),
        Some(BankingError::InaccessibleAccount(_)) => "inaccessible".to_owned(),
        Some(BankingError::Request { response, .. }) => format!("request:{}", response.status().as_u16()),
        _ => "error".to_owned(),
    }
}

/// The account's movements, balances and pagination marker, as the fixture's `$effects` reads
/// them. A movement either app made has an id of its own, so only the seeded ones keep theirs.
async fn effects(account: &Account, known: &[String]) -> laravel::Result<Value> {
    let id = account.id;
    let mut movements = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'external_transaction_id', external_transaction_id, \
         'dedup_fingerprint', dedup_fingerprint, 'description', description, \
         'original_description', original_description, 'transaction_date', transaction_date, \
         'amount', amount, 'currency_code', currency_code, 'source', source, \
         'creditor_name', creditor_name, 'debtor_name', debtor_name, 'raw_data', raw_data, \
         'in_space', space_id <=> '{space}', 'deleted', deleted_at IS NOT NULL)) AS CHAR) \
         FROM transactions WHERE account_id = '{id}'",
        space = account.space_id.map(|space| space.to_string()).unwrap_or_default(),
    ))
    .await?;
    for movement in &mut movements {
        for flag in ["in_space", "deleted"] {
            movement[flag] = json!(movement[flag] == json!(1) || movement[flag] == json!(true));
        }
    }
    let balances = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_ARRAY(balance_date, balance, derived = 1)) AS CHAR) \
         FROM (SELECT * FROM account_balances WHERE account_id = '{id}' ORDER BY balance_date) AS ordered"
    ))
    .await?
    .into_iter()
    .map(|row| json!([row[0], row[1], row[2] == json!(1) || row[2] == json!(true)]))
    .collect::<Vec<_>>();
    let marker = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(transactions_paginate_before) AS CHAR) FROM accounts WHERE id = '{id}'"
    ))
    .await?;

    Ok(json!({
        "transactions": comparable(movements, known),
        "balances": balances,
        "paginate_before": marker.first().cloned().unwrap_or(Value::Null),
    }))
}

/// Movements in one order whatever the app, with the id of one a step made blanked out.
fn comparable(mut movements: Vec<Value>, known: &[String]) -> Vec<Value> {
    for movement in &mut movements {
        if !known.iter().any(|id| movement["id"] == json!(id)) {
            movement["id"] = json!("new");
        }
    }
    movements.sort_by_cached_key(|movement| {
        [
            "id",
            "external_transaction_id",
            "dedup_fingerprint",
            "transaction_date",
            "description",
            "amount",
        ]
        .map(|field| movement[field].to_string())
    });

    movements
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
    let events = event::fake().only::<TransactionCreated>();
    let provider = EnableBankingProvider::new("test-app-id", support::enable_banking_key());
    let mut tally = Tally::default();

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        let mut sql = vec![json!("DELETE FROM banks")];
        sql.extend(scenario["sql"].as_array().expect("inserts").iter().cloned());
        replay(&json!(sql)).await?;
        tally.accounts += 1;
        let account_id: Uuid = scenario["account"].as_str().expect("an account").parse()?;
        let known: Vec<String> = serde_json::from_value(scenario["known"].clone())?;
        let mut expected_effects = Value::Null;
        // Once a step stored the balances PHP's bug got wrong, later steps build on them.
        let mut balances_part = false;

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            let op = step["op"].as_str().expect("an op");
            *tally.steps.entry(op.to_owned()).or_default() += 1;
            let label = format!("group {index}, scenario {number}, step {step_number} ({op})");
            let fake = fake_replying(&step["answers"]);
            let events_before = events.dispatched::<TransactionCreated>().len();
            let mut account = Account::query()
                .filter(Account::id.eq(account_id))
                .first()
                .await?
                .expect("the account");

            let call = &step["call"];
            if op == "transactions" && call["save_daily_balances"] == json!(true) {
                let derived = derived_days(&format!("= '{account_id}'")).await?;
                balances_part |= closes_days_unlike_the_recording(&step["answers"], &derived, &account.currency_code);
            }
            let result = match op {
                "transactions" => transaction_sync::sync(
                    &provider,
                    &mut account,
                    SyncWindow {
                        date_from: call["date_from"].as_str().expect("a start").to_owned(),
                        date_to: call["date_to"].as_str().expect("an end"),
                        strategy: call["strategy"].as_str(),
                        save_daily_balances: call["save_daily_balances"] == json!(true),
                        bank_balance_day: None,
                        page_budget: call["page_budget"]
                            .as_u64()
                            .map_or(usize::MAX, |budget| usize::try_from(budget).expect("a budget")),
                    },
                )
                .await
                .map(|created| json!(created)),
                "balances" => balance_sync::sync(&provider, &account).await.map(|_| Value::Null),
                _ => balance_sync::calculate_historical_balances(&account)
                    .await
                    .map(|()| Value::Null),
            };
            let outcome = match result {
                Ok(returned) => json!({ "returned": returned }),
                Err(error) => json!({ "failed": failure(&error) }),
            };
            *tally
                .outcomes
                .entry(outcome["failed"].as_str().unwrap_or("returned").to_owned())
                .or_default() += 1;
            compared(
                &format!("{label} outcome"),
                &outcome,
                &step["outcome"],
                &mut tally.mismatches,
            );

            let requests: Vec<Value> = fake
                .sent()
                .iter()
                .map(|request| json!({ "method": request.method().as_str(), "url": request.url() }))
                .collect();
            tally.provider_requests += requests.len();
            compared(
                &format!("{label} sent"),
                &json!(requests),
                &step["sent"],
                &mut tally.mismatches,
            );

            let dispatched = events.dispatched::<TransactionCreated>().len() - events_before;
            tally.events += dispatched;
            compared(
                &format!("{label} events"),
                &json!(dispatched),
                &step["events"],
                &mut tally.mismatches,
            );

            // The fixture leaves out effects a step didn't change.
            if !step["effects"].is_null() {
                expected_effects = step["effects"].clone();
                expected_effects["transactions"] = json!(comparable(
                    serde_json::from_value(expected_effects["transactions"].clone())?,
                    &known
                ));
            }
            let mut actual_effects = effects(&account, &known).await?;
            let mut expected = expected_effects.clone();
            if balances_part {
                tally.balances_left_out += 1;
                actual_effects["balances"] = Value::Null;
                expected["balances"] = Value::Null;
            }
            compared(
                &format!("{label} effects"),
                &actual_effects,
                &expected,
                &mut tally.mismatches,
            );
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(tally.accounts >= 20, "only {} accounts compared", tally.accounts);
    let steps: usize = tally.steps.values().sum();
    assert!(
        tally.balances_left_out * 2 <= steps,
        "balances left out of {} of {steps} steps",
        tally.balances_left_out
    );
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches over {} accounts, steps {:?}:\n{}",
        tally.mismatches.len(),
        tally.accounts,
        tally.steps,
        tally.mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    eprintln!(
        "{} accounts, steps {:?}, outcomes {:?}, {} provider requests, {} TransactionCreated events, \
         balances left out of {} steps: 0 mismatches",
        tally.accounts, tally.steps, tally.outcomes, tally.provider_requests, tally.events, tally.balances_left_out
    );
}

#[laravel::test]
async fn syncing_random_accounts_matches_the_recording(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

#[laravel::test]
async fn walking_random_balance_histories_matches_the_recording(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}
