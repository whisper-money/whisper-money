//! `BalanceSyncServiceTest.php` and the in-process half of `RecalculateHistoricalBalancesJobTest.php`:
//! an Enable Banking account's balance, and the daily balances worked out backwards from it. The
//! provider is faked: no test reaches it.

use crate::support::{self, QueryLog};
use app::enums::TransactionSource;
use app::jobs::banking::RecalculateHistoricalBalancesJob;
use app::models::{Account, AccountBalance, BankingConnection, Transaction, User};
use app::services::banking::balance_sync;
use app::services::banking::enable_banking::EnableBankingProvider;
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::json;

async fn connected_account() -> laravel::Result<(User, Account)> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("ext-123".to_owned()),
        currency_code: "EUR",
    })
    .await?;

    Ok((user, account))
}

fn day(date: &str) -> Date {
    date.parse().expect("a date")
}

async fn balance(account: &Account, date: &str, amount: i64) -> laravel::Result<AccountBalance> {
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: day(date),
        balance: amount,
    })
    .await
}

async fn movement(
    account: &Account,
    date: &str,
    amount: i64,
    source: TransactionSource,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        transaction_date: day(date),
        amount: amount,
        source: source,
    })
    .await
}

async fn bank(account: &Account, date: &str, amount: i64) -> laravel::Result<Transaction> {
    movement(account, date, amount, TransactionSource::EnableBanking).await
}

async fn imported(account: &Account, date: &str, amount: i64) -> laravel::Result<Transaction> {
    movement(account, date, amount, TransactionSource::Imported).await
}

/// The account's balances by day, oldest first.
async fn balances(account: &Account) -> laravel::Result<Vec<(String, i64)>> {
    Ok(AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date.asc())
        .get()
        .await?
        .into_iter()
        .map(|balance| (balance.balance_date.to_string(), balance.balance))
        .collect())
}

async fn balance_on(account: &Account, date: &str) -> laravel::Result<Option<i64>> {
    Ok(balances(account)
        .await?
        .into_iter()
        .find(|(day, _)| day == date)
        .map(|(_, balance)| balance))
}

fn days(rows: &[(&str, i64)]) -> Vec<(String, i64)> {
    rows.iter()
        .map(|(date, balance)| ((*date).to_owned(), *balance))
        .collect()
}

#[laravel::test]
async fn the_walk_derives_each_days_balance_from_the_movements_after_it(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-02-10", 100_000).await?;
    bank(&account, "2026-02-10", -5000).await?;
    bank(&account, "2026-02-08", 20_000).await?;
    bank(&account, "2026-02-05", -10_000).await?;

    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(
        balances(&account).await?,
        days(&[("2026-02-05", 85_000), ("2026-02-08", 105_000), ("2026-02-10", 100_000)])
    );

    Ok(())
}

#[laravel::test]
async fn the_walk_counts_a_moved_transaction_on_the_day_the_bank_gave_it(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-02-10", 100_000).await?;
    let mut moved = bank(&account, "2026-02-08", 20_000).await?;
    update!(moved {
        transaction_date: day("2026-02-10")
    })
    .await?;
    bank(&account, "2026-02-05", -10_000).await?;

    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(balance_on(&account, "2026-02-08").await?, Some(100_000));
    assert_eq!(balance_on(&account, "2026-02-05").await?, Some(80_000));

    Ok(())
}

#[laravel::test]
async fn the_walk_sums_the_movements_of_a_day(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-02-10", 100_000).await?;
    bank(&account, "2026-02-08", -3000).await?;
    bank(&account, "2026-02-08", -7000).await?;

    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(
        balances(&account).await?,
        days(&[("2026-02-08", 100_000), ("2026-02-10", 100_000)])
    );

    Ok(())
}

#[laravel::test]
async fn the_walk_leaves_a_balance_it_did_not_write_alone(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-02-10", 100_000).await?;
    balance(&account, "2026-02-05", 77_777).await?;
    bank(&account, "2026-02-08", 20_000).await?;
    bank(&account, "2026-02-05", -10_000).await?;

    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(balances(&account).await?.len(), 3);
    assert_eq!(balance_on(&account, "2026-02-05").await?, Some(77_777));

    Ok(())
}

#[laravel::test]
async fn the_walk_needs_a_balance_and_a_movement(_app: Application) -> laravel::Result<()> {
    let (_, without_balance) = connected_account().await?;
    bank(&without_balance, "2026-02-08", -5000).await?;
    let (_, without_movements) = connected_account().await?;
    balance(&without_movements, "2026-02-10", 100_000).await?;

    balance_sync::calculate_historical_balances(&without_balance).await?;
    balance_sync::calculate_historical_balances(&without_movements).await?;

    assert_eq!(balances(&without_balance).await?, []);
    assert_eq!(balances(&without_movements).await?, days(&[("2026-02-10", 100_000)]));

    Ok(())
}

#[laravel::test]
async fn the_balance_the_bank_reports_is_stored_as_reported(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    create!(AccountBalance::factory().derived() {
        account_id: account.id,
        balance_date: day("2026-03-10"),
        balance: 100_000,
    })
    .await?;
    let _fake = http::fake().with(
        "api.enablebanking.com/accounts/ext-123/balances",
        http::response().json(json!({
            "balances": [{
                "balance_type": "CLBD",
                "balance_amount": { "amount": "1234.56" },
                "reference_date": "2026-03-10",
            }],
        })),
    );

    balance_sync::sync(
        &EnableBankingProvider::new("test-app-id", support::enable_banking_key()),
        &account,
    )
    .await?;

    let stored = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .first()
        .await?
        .expect("a balance");
    assert_eq!((stored.balance, stored.derived), (123_456, false));

    Ok(())
}

/// An account whose bank reported March and January but never February, the missing month maybe
/// present as imported movements. Reference balance: 100000 at the end of Mar 10.
async fn account_with_a_gap_in_its_bank_history(with_imported_gap: bool) -> laravel::Result<(User, Account)> {
    let (user, account) = connected_account().await?;
    balance(&account, "2026-03-10", 100_000).await?;
    bank(&account, "2026-03-10", -5000).await?;
    bank(&account, "2026-03-05", 2000).await?;
    if with_imported_gap {
        imported(&account, "2026-02-20", -30_000).await?;
        imported(&account, "2026-02-10", 8000).await?;
    }
    bank(&account, "2026-01-25", -1000).await?;

    Ok((user, account))
}

#[laravel::test]
async fn the_walk_subtracts_imported_movements_the_bank_left_out(_app: Application) -> laravel::Result<()> {
    let (_, account) = account_with_a_gap_in_its_bank_history(true).await?;

    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(
        balances(&account).await?,
        days(&[
            ("2026-01-25", 125_000),
            ("2026-02-10", 133_000),
            ("2026-02-20", 103_000),
            ("2026-03-05", 105_000),
            ("2026-03-10", 100_000),
        ])
    );

    Ok(())
}

#[laravel::test]
async fn the_walk_corrects_what_it_derived_but_not_what_the_bank_said(_app: Application) -> laravel::Result<()> {
    let (_, account) = account_with_a_gap_in_its_bank_history(false).await?;
    // What a daily sync left behind on Mar 5 back when that was the current day.
    balance(&account, "2026-03-05", 99_999).await?;

    balance_sync::calculate_historical_balances(&account).await?;
    assert_eq!(balance_on(&account, "2026-01-25").await?, Some(103_000));

    imported(&account, "2026-02-20", -30_000).await?;
    imported(&account, "2026-02-10", 8000).await?;
    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(balance_on(&account, "2026-03-05").await?, Some(99_999));
    assert_eq!(balance_on(&account, "2026-02-20").await?, Some(103_000));
    assert_eq!(balance_on(&account, "2026-02-10").await?, Some(133_000));
    assert_eq!(balance_on(&account, "2026-01-25").await?, Some(125_000));

    Ok(())
}

#[laravel::test]
async fn the_walk_leaves_a_balance_the_user_set_alone(app: Application) -> laravel::Result<()> {
    let (user, account) = account_with_a_gap_in_its_bank_history(true).await?;
    balance_sync::calculate_historical_balances(&account).await?;
    assert_eq!(balance_on(&account, "2026-02-20").await?, Some(103_000));

    app.post(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .json(json!({ "balance_date": "2026-02-20", "balance": 55_555 }))
        .await
        .assert_created();
    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(balance_on(&account, "2026-02-20").await?, Some(55_555));
    assert_eq!(balance_on(&account, "2026-01-25").await?, Some(125_000));

    Ok(())
}

#[laravel::test]
async fn the_walk_ignores_hand_entered_movements(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-03-10", 100_000).await?;
    bank(&account, "2026-03-10", -5000).await?;
    movement(&account, "2026-03-05", -50_000, TransactionSource::ManuallyCreated).await?;
    bank(&account, "2026-03-01", 1000).await?;

    balance_sync::calculate_historical_balances(&account).await?;

    assert_eq!(balance_on(&account, "2026-03-05").await?, None);
    assert_eq!(balance_on(&account, "2026-03-01").await?, Some(105_000));

    Ok(())
}

#[laravel::test]
async fn the_job_walks_a_connected_account_but_not_one_disconnected_since(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-03-10", 100_000).await?;
    bank(&account, "2026-03-01", -5000).await?;
    imported(&account, "2026-02-20", -30_000).await?;

    RecalculateHistoricalBalancesJob {
        account: account.clone(),
    }
    .dispatch()
    .await?;

    assert_eq!(balance_on(&account, "2026-03-01").await?, Some(100_000));
    assert_eq!(balance_on(&account, "2026-02-20").await?, Some(105_000));

    let (_, mut disconnected) = connected_account().await?;
    balance(&disconnected, "2026-03-10", 100_000).await?;
    bank(&disconnected, "2026-03-01", -5000).await?;
    let job = RecalculateHistoricalBalancesJob {
        account: disconnected.clone(),
    };
    update!(disconnected {
        banking_connection_id: None::<laravel::str::Uuid>
    })
    .await?;
    job.dispatch().await?;

    assert_eq!(balances(&disconnected).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn the_walk_writes_the_missing_balances_in_one_query(_app: Application) -> laravel::Result<()> {
    let (_, account) = connected_account().await?;
    balance(&account, "2026-02-10", 100_000).await?;
    for day in 5..=10 {
        bank(&account, &format!("2026-02-{day:02}"), -1000).await?;
    }
    let queries = QueryLog::start();

    balance_sync::calculate_historical_balances(&account).await?;

    let writes = queries
        .take()
        .into_iter()
        .filter(|sql| sql.contains("account_balances") && sql.to_lowercase().contains("insert"))
        .count();
    assert_eq!(writes, 1);
    assert_eq!(balances(&account).await?.len(), 6);

    Ok(())
}
