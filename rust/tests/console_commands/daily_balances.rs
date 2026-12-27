//! `banking:repair-daily-balances`: the balances the sync stored wrong before #1905, put right from
//! the payloads of the stored transactions, and nothing else touched.

use app::enums::BankingProvider;
use app::models::{Account, AccountBalance, Bank, BankingConnection, Transaction, User};
use app::services::transaction_splitter::{self, Part};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const REPAIR: &str = "banking:repair-daily-balances";

fn day(day: &str) -> Date {
    day.parse().expect("a date")
}

async fn account() -> laravel::Result<Account> {
    let user = User::factory().onboarded().create().await?;
    let connection =
        create!(BankingConnection::factory() { user_id: user.id, provider: BankingProvider::EnableBanking }).await?;
    let bank = create!(Bank::factory() { name: "Test Bank" }).await?;

    create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("ext-123".to_owned()),
        bank_id: Some(bank.id),
        currency_code: "EUR",
    })
    .await
}

/// A payload as the bank sends it, `amount` signed, with the balance after it when it gives one.
fn payload(date: &str, amount: i32, balance_after: Option<i32>) -> Value {
    let mut payload = json!({
        "transaction_amount": { "amount": format!("{}.00", amount.abs()), "currency": "EUR" },
        "credit_debit_indicator": if amount < 0 { "DBIT" } else { "CRDT" },
        "booking_date": date,
    });
    if let Some(balance) = balance_after {
        payload["balance_after_transaction"] = json!({ "amount": format!("{balance}.00"), "currency": "EUR" });
    }

    payload
}

async fn store(account: &Account, payload: Value) -> laravel::Result<Transaction> {
    let amount: f64 = payload["transaction_amount"]["amount"]
        .as_str()
        .and_then(|amount| amount.parse().ok())
        .expect("an amount");
    let sign = if payload["credit_debit_indicator"] == "DBIT" {
        -1
    } else {
        1
    };
    let date = day(payload["booking_date"].as_str().expect("a date"));

    #[allow(clippy::cast_possible_truncation, reason = "whole euros")]
    create!(Transaction::factory().enable_banking() {
        user_id: account.user_id,
        account_id: account.id,
        transaction_date: date,
        amount: sign * (amount * 100.0) as i64,
        currency_code: "EUR",
        raw_data: Some(payload),
    })
    .await
}

/// Spends 50, 30 and 20 on `date`, which opened on `opening` and so closed 100 below it.
async fn store_day(account: &Account, date: &str, opening: i32) -> laravel::Result<Vec<Transaction>> {
    Ok(vec![
        store(account, payload(date, -30, Some(opening - 80))).await?,
        store(account, payload(date, -50, Some(opening - 50))).await?,
        store(account, payload(date, -20, Some(opening - 100))).await?,
    ])
}

async fn store_balance(account: &Account, date: &str, balance: i64, derived: bool) -> laravel::Result<()> {
    create!(AccountBalance {
        account_id: account.id,
        balance_date: day(date),
        balance: balance,
        derived: derived,
    })
    .await?;

    Ok(())
}

async fn balances(account: &Account) -> laravel::Result<Vec<(String, i64, bool)>> {
    Ok(AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await?
        .into_iter()
        .map(|balance| (balance.balance_date.to_string(), balance.balance, balance.derived))
        .collect())
}

fn balance(date: &str, balance: i64, derived: bool) -> (String, i64, bool) {
    (date.to_owned(), balance, derived)
}

#[laravel::test]
async fn a_dry_run_reports_what_it_would_fix_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let account = account().await?;
    store_day(&account, "2025-01-15", 1000).await?;
    store_day(&account, "2025-01-16", 900).await?;
    store_balance(&account, "2025-01-15", 95_000, false).await?;
    store_balance(&account, "2025-01-16", 78_000, true).await?;

    app.command(REPAIR)
        .await
        .assert_successful()
        .assert_output_contains("| Test Bank | EUR      | 1        | 2            | 0             | 1      | 1                | 0                     | 0                 | 0            | €35.00             | €50.00             |")
        .assert_output_contains(&format!("| {} | Test Bank | 2           | €50.00             |", account.id))
        .assert_output_contains("Dry run: nothing was written. 2 day(s) to fix with --apply.");

    assert_eq!(
        balances(&account).await?,
        [
            balance("2025-01-15", 95_000, false),
            balance("2025-01-16", 78_000, true)
        ]
    );

    Ok(())
}

#[laravel::test]
async fn it_fixes_only_the_syncs_mistakes_and_derived_balances_and_only_once(app: Application) -> laravel::Result<()> {
    let account = account().await?;
    for (date, opening) in [
        ("2025-01-13", 1100),
        ("2025-01-14", 1000),
        ("2025-01-15", 900),
        ("2025-01-16", 800),
        ("2025-01-17", 700),
    ] {
        store_day(&account, date, opening).await?;
    }
    // The 13th has no balance; the 14th is right, the 15th the balance after its first transaction,
    // the 16th the app's own and the 17th one no transaction leaves, so it may be the user's.
    store_balance(&account, "2025-01-14", 90_000, false).await?;
    store_balance(&account, "2025-01-15", 85_000, false).await?;
    store_balance(&account, "2025-01-16", 88_000, true).await?;
    store_balance(&account, "2025-01-17", 12_345, false).await?;
    let repaired = [
        balance("2025-01-14", 90_000, false),
        balance("2025-01-15", 80_000, false),
        balance("2025-01-16", 70_000, false),
        balance("2025-01-17", 12_345, false),
    ];

    app.command(&format!("{REPAIR} --apply"))
        .await
        .assert_successful()
        .assert_output_contains("Fixed 2 of 2 day(s).");
    assert_eq!(balances(&account).await?, repaired);

    app.command(&format!("{REPAIR} --apply"))
        .await
        .assert_successful()
        .assert_output_contains("Fixed 0 of 0 day(s).");
    assert_eq!(balances(&account).await?, repaired);

    Ok(())
}

#[laravel::test]
async fn it_reads_the_payloads_whatever_the_user_did_to_the_transactions(app: Application) -> laravel::Result<()> {
    let account = account().await?;
    let mut edited = store_day(&account, "2025-01-14", 1000).await?;
    update!(edited[2] { transaction_date: day("2025-01-20"), amount: -1 }).await?;
    let mut deleted = store_day(&account, "2025-01-15", 900).await?;
    update!(deleted[2] { deleted_at: Some(laravel::now().timestamp()) }).await?;
    let split = store_day(&account, "2025-01-16", 800).await?;
    let part = |amount| Part {
        amount,
        category_id: None,
        label_ids: Vec::new(),
    };
    transaction_splitter::split(&split[2], &[part(-500), part(-1500)]).await?;
    // Stored twice, under two ids of the bank's.
    store_day(&account, "2025-01-17", 700).await?;
    store(&account, payload("2025-01-17", -50, Some(650))).await?;
    let days = [
        ("2025-01-14", 95_000, 90_000),
        ("2025-01-15", 85_000, 80_000),
        ("2025-01-16", 75_000, 70_000),
        ("2025-01-17", 65_000, 60_000),
    ];
    for (date, wrong, _) in days {
        store_balance(&account, date, wrong, false).await?;
    }

    app.command(&format!("{REPAIR} --apply")).await.assert_successful();

    assert_eq!(
        balances(&account).await?,
        days.map(|(date, _, closing)| balance(date, closing, false))
    );

    Ok(())
}

#[laravel::test]
async fn it_leaves_a_day_its_transactions_do_not_prove(app: Application) -> laravel::Result<()> {
    let account = account().await?;
    // Listed oldest first on the 10th, which says nothing of how the other days were stored.
    store(&account, payload("2025-01-10", -10, Some(1010))).await?;
    store(&account, payload("2025-01-10", -10, Some(1000))).await?;
    // The movement between the two is missing.
    store(&account, payload("2025-01-11", -50, Some(950))).await?;
    store(&account, payload("2025-01-11", -20, Some(700))).await?;
    // One without a balance, one not settled, one in another currency, one with no payload.
    let mut pending = payload("2025-01-13", -5, Some(895));
    pending["status"] = json!("PDNG");
    let mut foreign = payload("2025-01-14", -5, Some(895));
    foreign["transaction_amount"]["currency"] = json!("USD");
    for unknown in [payload("2025-01-12", -5, None), pending, foreign] {
        store_day(&account, unknown["booking_date"].as_str().expect("a date"), 1000).await?;
        store(&account, unknown).await?;
    }
    store_day(&account, "2025-01-15", 1000).await?;
    let mut without_payload = store(&account, payload("2025-01-15", -5, None)).await?;
    update!(without_payload {
        raw_data: None::<Value>
    })
    .await?;
    let days = ["2025-01-11", "2025-01-12", "2025-01-13", "2025-01-14", "2025-01-15"];
    for date in days {
        store_balance(&account, date, 95_000, true).await?;
    }

    app.command(&format!("{REPAIR} --apply --account={}", account.id))
        .await
        .assert_successful()
        .assert_output_contains("| 2025-01-10 | -              | €1,000.00       | No balance stored |")
        .assert_output_contains("| 2025-01-15 | €950.00        | -               | Not provable      |")
        .assert_output_contains("Fixed 0 of 0 day(s).");

    assert_eq!(balances(&account).await?, days.map(|date| balance(date, 95_000, true)));

    Ok(())
}

#[laravel::test]
async fn it_leaves_linked_accounts_and_today_alone(app: Application) -> laravel::Result<()> {
    let mut linked = account().await?;
    store_day(&linked, "2025-01-15", 1000).await?;
    store_balance(&linked, "2025-01-15", 95_000, false).await?;
    update!(linked {
        linked_at: Some(laravel::now().timestamp())
    })
    .await?;
    let current = account().await?;
    let today = laravel::now().date().to_string();
    store_day(&current, &today, 1000).await?;
    store_balance(&current, &today, 95_000, false).await?;

    app.command(&format!("{REPAIR} --apply"))
        .await
        .assert_successful()
        .assert_output_contains("Fixed 0 of 0 day(s).");
    app.command(&format!("{REPAIR} --apply --account={}", linked.id))
        .await
        .assert_failed()
        .assert_output_contains("No account to check");

    assert_eq!(balances(&linked).await?, [balance("2025-01-15", 95_000, false)]);
    assert_eq!(balances(&current).await?, [balance(&today, 95_000, false)]);

    Ok(())
}

#[laravel::test]
async fn it_leaves_alone_a_disconnected_account_whose_balances_are_its_users(app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    store_day(&account, "2025-01-15", 1000).await?;
    store_day(&account, "2025-01-16", 900).await?;
    store_balance(&account, "2025-01-15", 95_000, false).await?;
    store_balance(&account, "2025-01-16", 78_000, true).await?;
    update!(account {
        banking_connection_id: None::<laravel::str::Uuid>
    })
    .await?;

    app.command(&format!("{REPAIR} --apply"))
        .await
        .assert_successful()
        .assert_output_contains("No account to check");

    assert_eq!(
        balances(&account).await?,
        [
            balance("2025-01-15", 95_000, false),
            balance("2025-01-16", 78_000, true)
        ]
    );

    Ok(())
}

#[laravel::test]
async fn account_narrows_the_repair_and_lists_its_days(app: Application) -> laravel::Result<()> {
    let (one, other) = (account().await?, account().await?);
    for account in [&one, &other] {
        store_day(account, "2025-01-15", 1000).await?;
        store_balance(account, "2025-01-15", 95_000, false).await?;
    }

    app.command(&format!("{REPAIR} --apply --account={}", one.id))
        .await
        .assert_successful()
        .assert_output_contains("| 2025-01-15 | €950.00        | €900.00         | To fix |")
        .assert_output_contains("Fixed 1 of 1 day(s).");

    assert_eq!(balances(&one).await?, [balance("2025-01-15", 90_000, false)]);
    assert_eq!(balances(&other).await?, [balance("2025-01-15", 95_000, false)]);

    Ok(())
}
