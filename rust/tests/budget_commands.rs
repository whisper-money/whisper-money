//! The budget repair commands: `budgets:resnapshot-foreign-currency`
//! (`ResnapshotForeignCurrencyBudgetsTest.php`) and `budgets:reassign-labeled`
//! (`CatchAllBudgetTest.php`).

use app::enums::CategoryType;
use app::models::{Account, Budget, BudgetPeriod, BudgetTransaction, Category, ExchangeRate, Label, Transaction, User};
use app::services::budget_transactions::BudgetTransactions;
use laravel::http::client;
use laravel::mail;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::json;

/// An EUR user's October budget holding, as the bug stored them, a 100 USD expense left
/// unconverted and a 30 EUR one already right (`staleForeignCurrencyBudget()`). 1 EUR buys 2 USD
/// on the day, so the USD one should weigh 50 EUR.
struct Stale {
    user: User,
    period: BudgetPeriod,
    usd: Transaction,
    eur: Transaction,
}

async fn stale_budget(user: User) -> laravel::Result<Stale> {
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let budget = create!(Budget::factory().monthly() { user_id: user.id }).await?;
    budget.categories().attach(category.id).await?;
    let period = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 1),
        end_date: date(2026, 10, 31),
        allocated_amount: 100_000,
    })
    .await?;

    let mut expenses = Vec::new();
    for (currency, amount) in [("USD", -10_000), ("EUR", -3_000)] {
        let transaction = create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            currency_code: currency,
            amount,
            transaction_date: date(2026, 10, 10),
        })
        .await?;
        BudgetTransaction::query()
            .filter(BudgetTransaction::transaction_id.eq(transaction.id))
            .delete()
            .await?;
        create!(BudgetTransaction {
            budget_period_id: period.id,
            transaction_id: transaction.id,
            amount: -amount
        })
        .await?;
        expenses.push(transaction);
    }
    let eur = expenses.pop().expect("the EUR expense");
    let usd = expenses.pop().expect("the USD expense");

    Ok(Stale { user, period, usd, eur })
}

async fn setup(app: &Application) -> laravel::Result<Stale> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    create!(ExchangeRate::factory() { base_currency: "eur", date: date(2026, 10, 10), rates: json!({ "usd": 2.0 }) })
        .await?;
    let user = create!(User::factory() { currency_code: "EUR" }).await?;

    stale_budget(user).await
}

async fn stored(transaction: &Transaction, period: &BudgetPeriod) -> laravel::Result<Option<i64>> {
    BudgetTransaction::query()
        .filter(
            BudgetTransaction::transaction_id.eq(transaction.id) & BudgetTransaction::budget_period_id.eq(period.id),
        )
        .value(BudgetTransaction::amount)
        .await
}

async fn fresh(period: &BudgetPeriod) -> laravel::Result<BudgetPeriod> {
    BudgetPeriod::query()
        .filter(BudgetPeriod::id.eq(period.id))
        .first_or_fail()
        .await
}

#[laravel::test]
async fn a_dry_run_reports_what_would_change_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let stale = setup(&app).await?;

    app.command("budgets:resnapshot-foreign-currency")
        .await
        .assert_successful()
        .assert_error_output_contains("DRY RUN")
        .assert_error_output_contains(
            "1 budget row(s) across 1 user(s) and 1 budget period(s) would be rewritten. Spending delta: -50.00 EUR.",
        );
    assert_eq!(stored(&stale.usd, &stale.period).await?, Some(10_000));

    Ok(())
}

#[laravel::test]
async fn force_converts_the_foreign_currency_row_and_leaves_the_same_currency_one_alone(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let stale = setup(&app).await?;

    app.command("budgets:resnapshot-foreign-currency --force")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "1 budget row(s) across 1 user(s) and 1 budget period(s) were rewritten. Spending delta: -50.00 EUR.",
        );
    assert_eq!(stored(&stale.usd, &stale.period).await?, Some(5_000));
    assert_eq!(stored(&stale.eur, &stale.period).await?, Some(3_000));

    Ok(())
}

#[laravel::test]
async fn a_second_run_finds_nothing_left_to_change(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let stale = setup(&app).await?;
    app.command("budgets:resnapshot-foreign-currency --force")
        .await
        .assert_successful();

    app.command("budgets:resnapshot-foreign-currency --force")
        .await
        .assert_successful()
        .assert_error_output_contains("0 budget row(s) were rewritten");
    assert_eq!(stored(&stale.usd, &stale.period).await?, Some(5_000));

    Ok(())
}

#[laravel::test]
async fn user_only_repairs_that_users_rows(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let stale = setup(&app).await?;
    let other = stale_budget(create!(User::factory() { currency_code: "EUR" }).await?).await?;

    app.command_args([
        "budgets:resnapshot-foreign-currency",
        "--force",
        "--user",
        &stale.user.id.to_string(),
    ])
    .await
    .assert_successful()
    .assert_error_output_contains("1 budget row(s) across 1 user(s)");
    assert_eq!(stored(&stale.usd, &stale.period).await?, Some(5_000));
    assert_eq!(stored(&other.usd, &other.period).await?, Some(10_000));

    Ok(())
}

#[laravel::test]
async fn an_unknown_user_fails_without_writing(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let stale = setup(&app).await?;

    for user in ["not-a-uuid", "00000000-0000-4000-8000-000000000000"] {
        app.command_args(["budgets:resnapshot-foreign-currency", "--force", "--user", user])
            .await
            .assert_failed();
    }
    assert_eq!(stored(&stale.usd, &stale.period).await?, Some(10_000));

    Ok(())
}

#[laravel::test]
async fn a_deleted_user_is_an_unknown_user(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let mut stale = setup(&app).await?;
    update!(stale.user { deleted_at: Some(laravel::now()) }).await?;

    app.command_args([
        "budgets:resnapshot-foreign-currency",
        "--force",
        "--user",
        &stale.user.id.to_string(),
    ])
    .await
    .assert_failed();
    assert_eq!(stored(&stale.usd, &stale.period).await?, Some(10_000));

    Ok(())
}

#[laravel::test]
async fn the_repair_sends_no_email_and_resets_the_limit_alert_flags_of_the_periods_whose_total_changed(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let mail = mail::fake();
    let mut stale = setup(&app).await?;
    update!(stale.period { close_to_limit_notified: true, over_limit_notified: true }).await?;
    let untouched = create!(BudgetPeriod::factory() {
        budget_id: stale.period.budget_id,
        start_date: date(2026, 9, 1),
        end_date: date(2026, 9, 30),
        over_limit_notified: true,
    })
    .await?;

    app.command("budgets:resnapshot-foreign-currency --force")
        .await
        .assert_successful()
        .assert_error_output_contains("Limit alert flags were reset on 1 budget period(s).");
    mail.assert_nothing_sent();
    let period = fresh(&stale.period).await?;
    assert!(!period.close_to_limit_notified && !period.over_limit_notified);
    assert!(fresh(&untouched).await?.over_limit_notified);

    Ok(())
}

#[laravel::test]
async fn a_dry_run_reports_the_periods_whose_flags_would_be_reset_and_keeps_them(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let mut stale = setup(&app).await?;
    update!(stale.period { over_limit_notified: true }).await?;

    app.command("budgets:resnapshot-foreign-currency")
        .await
        .assert_successful()
        .assert_error_output_contains("Limit alert flags would be reset on 1 budget period(s).");
    assert!(fresh(&stale.period).await?.over_limit_notified);

    Ok(())
}

#[laravel::test]
async fn a_period_whose_rows_change_but_whose_total_does_not_keeps_its_flags(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let mut stale = setup(&app).await?;
    // Stored at 0 where it weighs 50 EUR: +50 EUR, cancelling the -50 EUR of the other USD row.
    let under_counted = create!(Transaction::factory() {
        user_id: stale.user.id,
        account_id: stale.usd.account_id,
        category_id: stale.usd.category_id,
        currency_code: "USD",
        amount: -10_000,
        transaction_date: date(2026, 10, 10),
    })
    .await?;
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(under_counted.id))
        .delete()
        .await?;
    create!(BudgetTransaction {
        budget_period_id: stale.period.id,
        transaction_id: under_counted.id,
        amount: 0_i64
    })
    .await?;
    update!(stale.period { over_limit_notified: true }).await?;

    app.command("budgets:resnapshot-foreign-currency --force")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "2 budget row(s) across 1 user(s) and 1 budget period(s) were rewritten. Spending delta: 0.00 EUR.",
        )
        .assert_error_output_contains("Limit alert flags were reset on 0 budget period(s).");
    assert_eq!(stored(&under_counted, &stale.period).await?, Some(5_000));
    assert!(fresh(&stale.period).await?.over_limit_notified);

    Ok(())
}

#[laravel::test]
async fn the_reported_delta_uses_the_user_currency_decimals(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    setup(&app).await?;
    // 10 USD buy 40000 COP, a currency with no decimals.
    create!(ExchangeRate::factory() { base_currency: "cop", date: date(2026, 10, 10), rates: json!({ "usd": 0.00025 }) })
        .await?;
    let mut cop = stale_budget(create!(User::factory() { currency_code: "COP" }).await?).await?;
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(cop.eur.id))
        .delete()
        .await?;
    update!(cop.usd { amount: -1_000_i64 }).await?;
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(cop.usd.id))
        .update()
        .amount(1_000)
        .await?;

    app.command_args([
        "budgets:resnapshot-foreign-currency",
        "--force",
        "--user",
        &cop.user.id.to_string(),
    ])
    .await
    .assert_successful()
    .assert_error_output_contains("Spending delta: +39000 COP.");
    assert_eq!(stored(&cop.usd, &cop.period).await?, Some(40_000));

    Ok(())
}

#[laravel::test]
async fn verbose_output_lists_every_row_that_changes(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let stale = setup(&app).await?;

    app.command("budgets:resnapshot-foreign-currency -v")
        .await
        .assert_successful()
        .assert_error_output_contains(&format!(
            "transaction {} (2026-10-10): 10000 → 5000 (minor units)",
            stale.usd.id
        ));

    Ok(())
}

#[laravel::test]
async fn the_reassign_command_moves_a_labeled_transaction_out_of_the_catch_all_budget(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let mail = mail::fake();
    let user = create!(User::factory() { currency_code: "USD" }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let catch_all_budget = create!(Budget::factory().catch_all() { user_id: user.id }).await?;
    let catch_all = create!(BudgetPeriod::factory() {
        budget_id: catch_all_budget.id,
        start_date: date(2026, 9, 15),
        end_date: date(2026, 11, 14),
    })
    .await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: Some(category.id),
        transaction_date: date(2026, 10, 15),
        amount: -1_000,
        currency_code: "USD",
    })
    .await?;
    BudgetTransactions::default()
        .assign_transaction(transaction.clone(), true)
        .await?;
    assert_eq!(stored(&transaction, &catch_all).await?, Some(1_000));
    // Labelled afterwards: attaching a label fires no model event, so nothing reassigned it.
    transaction.attach_labels([label.id]).await?;
    let tracked = create!(Budget::factory() { user_id: user.id }).await?;
    tracked.labels().attach(label.id).await?;
    let tracked_period = create!(BudgetPeriod::factory() {
        budget_id: tracked.id,
        start_date: date(2026, 9, 15),
        end_date: date(2026, 11, 14),
    })
    .await?;

    app.command("budgets:reassign-labeled --dry-run")
        .await
        .assert_successful();
    assert!(stored(&transaction, &catch_all).await?.is_some());

    app.command("budgets:reassign-labeled").await.assert_successful();
    assert!(stored(&transaction, &catch_all).await?.is_none());
    assert!(stored(&transaction, &tracked_period).await?.is_some());
    mail.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn a_resnapshot_converts_each_row_to_its_own_owners_currency(app: Application) -> laravel::Result<()> {
    let euros = setup(&app).await?;
    create!(ExchangeRate::factory() { base_currency: "usd", date: date(2026, 10, 10), rates: json!({ "eur": 0.5 }) })
        .await?;
    let american = create!(User::factory() { currency_code: "USD" }).await?;
    let dollars = stale_budget(american).await?;
    let snapshots = BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.is_in([euros.usd.id, dollars.eur.id]))
        .pluck(BudgetTransaction::id)
        .await?;

    let changed = BudgetTransactions::default().resnapshot(&snapshots).await?;

    assert_eq!(changed, 2);
    assert_eq!(stored(&euros.usd, &euros.period).await?, Some(5_000));
    assert_eq!(stored(&dollars.eur, &dollars.period).await?, Some(6_000));

    Ok(())
}
