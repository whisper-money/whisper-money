//! The balances the scheduler writes each month: `loans:generate-balances`, ported from the command
//! tests of `tests/Feature/LoanTest.php`, and `real-estate:apply-revaluation`, ported from
//! `tests/Feature/ApplyRealEstateRevaluationTest.php`.

use app::models::{Account, AccountBalance, LoanDetail, RealEstateDetail};
use app::support::dates::add_months_overflowing;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

fn months_ago(months: i32) -> Date {
    add_months_overflowing(laravel::time::today(), -months)
}

fn this_month() -> Date {
    laravel::time::today().first_of_month()
}

async fn record_balance(account: &Account, day: Date, balance: i64) -> laravel::Result<()> {
    create!(AccountBalance {
        account_id: account.id,
        balance_date: day,
        balance: balance
    })
    .await?;

    Ok(())
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<(Date, i64)>> {
    Ok(AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await?
        .into_iter()
        .map(|balance| (balance.balance_date, balance.balance))
        .collect())
}

async fn loan(started_months_ago: i32, term_months: i32, rate: &str, amount: i64) -> laravel::Result<Account> {
    let account = Account::factory().loan().create().await?;
    create!(LoanDetail::factory() {
        account_id: account.id,
        start_date: months_ago(started_months_ago),
        loan_term_months: term_months,
        annual_interest_rate: rate.parse::<Decimal>()?,
        original_amount: amount,
    })
    .await?;

    Ok(account)
}

/// A property revalued by `percentage` a year, with no balance yet.
async fn property(percentage: Option<&str>) -> laravel::Result<Account> {
    let account = Account::factory().real_estate().create().await?;
    let percentage = percentage.map(str::parse::<Decimal>).transpose()?;
    create!(RealEstateDetail::factory() {
        account_id: account.id,
        revaluation_percentage: percentage,
    })
    .await?;

    Ok(account)
}

#[laravel::test]
async fn generates_monthly_balance_entries_for_loan_accounts(app: Application) -> laravel::Result<()> {
    let account = loan(12, 360, "3.5", 20_000_000).await?;

    app.command("loans:generate-balances")
        .await
        .assert_successful()
        .assert_output_contains("Generating monthly loan balances...")
        .assert_output_contains("Generated 1 balance entries, skipped 0 (already exist)")
        .assert_error_output_missing("Generated");

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].0, this_month());
    assert!((19_500_000..19_800_000).contains(&balances[0].1));

    Ok(())
}

#[laravel::test]
async fn skips_loan_accounts_that_already_have_a_balance_for_current_month(app: Application) -> laravel::Result<()> {
    let account = loan(12, 360, "3.5", 20_000_000).await?;
    record_balance(&account, this_month(), 19_500_000).await?;

    app.command("loans:generate-balances")
        .await
        .assert_successful()
        .assert_output_contains("Generated 0 balance entries, skipped 1 (already exist)");

    assert_eq!(balances_of(&account).await?, [(this_month(), 19_500_000)]);

    Ok(())
}

#[laravel::test]
async fn skips_loan_accounts_without_loan_details(app: Application) -> laravel::Result<()> {
    let account = Account::factory().loan().create().await?;

    app.command("loans:generate-balances")
        .await
        .assert_successful()
        .assert_output_contains("Generated 0 balance entries, skipped 0 (already exist)");

    assert!(balances_of(&account).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn generates_correct_monthly_balance_when_existing_entries_differ_from_theoretical(
    app: Application,
) -> laravel::Result<()> {
    let account = loan(138, 333, "4.110", 7_991_346).await?;
    // Lower than the schedule says: the projection starts from it rather than jumping back up.
    record_balance(&account, add_months_overflowing(this_month(), -1), 4_489_670).await?;

    app.command("loans:generate-balances").await.assert_successful();

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 2);
    assert_eq!(balances[1].0, this_month());
    assert!((4_400_001..4_489_670).contains(&balances[1].1));

    Ok(())
}

#[laravel::test]
async fn names_each_loan_it_writes_and_leaves_deleted_ones_alone(app: Application) -> laravel::Result<()> {
    let mut account = loan(0, 12, "0", 1_200).await?;
    account.update().name("Hipoteca").await?;
    let mut deleted = loan(0, 12, "0", 1_200).await?;
    deleted.update().deleted_at(Some(laravel::now())).await?;

    let output = app
        .command("loans:generate-balances")
        .await
        .assert_successful()
        .output()
        .to_owned();

    assert_eq!(
        output,
        "Generating monthly loan balances...\nGenerated balance for: Hipoteca (1200 cents)\nGenerated 1 balance entries, skipped 0 (already exist)\n"
    );
    assert!(balances_of(&deleted).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn applies_the_annual_revaluation_monthly(app: Application) -> laravel::Result<()> {
    // 10,000,000 * (1 + 0.06)^(1/12) and 20,000,000 * (1 - 0.12)^(1/12).
    for (percentage, previous, expected) in [("6.00", 10_000_000, 10_048_676), ("-12.00", 20_000_000, 19_788_075)] {
        let account = property(Some(percentage)).await?;
        record_balance(&account, months_ago(1), previous).await?;

        app.command("real-estate:apply-revaluation").await.assert_successful();

        assert_eq!(
            balances_of(&account).await?,
            [(months_ago(1), previous), (laravel::time::today(), expected)]
        );
    }

    Ok(())
}

#[laravel::test]
async fn skips_accounts_that_have_no_existing_balance(app: Application) -> laravel::Result<()> {
    let account = property(Some("5.00")).await?;

    app.command("real-estate:apply-revaluation")
        .await
        .assert_successful()
        .assert_output_contains("Revaluation applied to 0 account(s), skipped 1.");

    assert!(balances_of(&account).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn skips_accounts_without_a_revaluation_percentage(app: Application) -> laravel::Result<()> {
    for percentage in [None, Some("0.00")] {
        let account = property(percentage).await?;
        record_balance(&account, months_ago(1), 10_000_000).await?;

        app.command("real-estate:apply-revaluation")
            .await
            .assert_successful()
            .assert_output_contains("Revaluation applied to 0 account(s), skipped 0.");

        assert_eq!(balances_of(&account).await?, [(months_ago(1), 10_000_000)]);
    }

    Ok(())
}

#[laravel::test]
async fn uses_the_latest_balance_for_revaluation_calculation(app: Application) -> laravel::Result<()> {
    let account = property(Some("12.00")).await?;
    record_balance(&account, months_ago(3), 5_000_000).await?;
    record_balance(&account, months_ago(1), 10_000_000).await?;

    app.command("real-estate:apply-revaluation").await.assert_successful();

    // 10,000,000 * (1.12)^(1/12), not 5,000,000's.
    assert_eq!(
        balances_of(&account).await?.last(),
        Some(&(laravel::time::today(), 10_094_888))
    );

    Ok(())
}

#[laravel::test]
async fn processes_multiple_real_estate_accounts(app: Application) -> laravel::Result<()> {
    let first = property(Some("12.00")).await?;
    record_balance(&first, months_ago(1), 10_000_000).await?;
    let second = property(Some("6.00")).await?;
    record_balance(&second, months_ago(1), 20_000_000).await?;

    app.command("real-estate:apply-revaluation")
        .await
        .assert_successful()
        .assert_output_contains("Revaluation applied to 2 account(s), skipped 0.");

    let today = laravel::time::today();
    assert_eq!(balances_of(&first).await?.last(), Some(&(today, 10_094_888)));
    assert_eq!(balances_of(&second).await?.last(), Some(&(today, 20_097_351)));

    Ok(())
}

#[laravel::test]
async fn updates_existing_balance_for_today_instead_of_creating_duplicate(app: Application) -> laravel::Result<()> {
    let account = property(Some("12.00")).await?;
    let today = laravel::time::today();
    record_balance(&account, today, 10_000_000).await?;

    app.command("real-estate:apply-revaluation").await.assert_successful();

    // Today's balance is the latest, so it is revalued in place.
    assert_eq!(balances_of(&account).await?, [(today, 10_094_888)]);

    Ok(())
}

#[laravel::test]
async fn skips_a_property_whose_account_was_deleted(app: Application) -> laravel::Result<()> {
    let mut account = property(Some("6.00")).await?;
    record_balance(&account, months_ago(1), 10_000_000).await?;
    account.update().deleted_at(Some(laravel::now())).await?;

    app.command("real-estate:apply-revaluation")
        .await
        .assert_successful()
        .assert_output_contains("Revaluation applied to 0 account(s), skipped 1.");

    assert_eq!(balances_of(&account).await?, [(months_ago(1), 10_000_000)]);

    Ok(())
}
