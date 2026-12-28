//! `LoanBalanceGeneratorService`, `RealEstateBalanceGeneratorService` and the jobs that run them,
//! ported from `tests/Feature/Services/HistoricalBalanceGeneratorServiceTest.php`,
//! `RealEstateBalanceGeneratorServiceTest.php` and `Jobs/GenerateHistoricalBalancesJobTest.php`.

use app::jobs::GenerateHistoricalLoanBalancesJob;
use app::models::{Account, AccountBalance, User};
use app::services::historical_balances::{self, BalanceLine};
use app::support::date_parsing::Moment;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};

async fn loan_on(app: &Application, today: &str) -> laravel::Result<Account> {
    app.travel_to(format!("{today}T12:00:00Z").parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;

    create!(Account::factory().loan() { user_id: user.id }).await
}

fn line(start_date: Date, start_amount: i64, current_amount: i64) -> BalanceLine {
    BalanceLine::from_day(start_date, start_amount, current_amount)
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

#[laravel::test]
async fn a_long_history_is_written_in_batches_without_gaps(app: Application) -> laravel::Result<()> {
    let account = loan_on(&app, "2026-06-15").await?;

    historical_balances::generate(&account, line(date(1980, 1, 15), 15_000_000, 3_000_000), None, None).await?;

    let balances = balances_of(&account).await?;
    assert!(balances.len() > 500);
    assert!(balances.windows(2).all(|pair| pair[0].0 < pair[1].0));
    assert_eq!(balances.first(), Some(&(date(1980, 1, 15), 15_000_000)));
    assert_eq!(balances.last(), Some(&(date(2026, 6, 15), 3_000_000)));

    Ok(())
}

#[laravel::test]
async fn the_history_runs_from_the_start_through_every_first_of_the_month_to_today(
    app: Application,
) -> laravel::Result<()> {
    let account = loan_on(&app, "2026-04-20").await?;

    historical_balances::generate(&account, line(date(2026, 1, 15), 15_000_000, 13_000_000), None, None).await?;

    let balances = balances_of(&account).await?;
    let dates: Vec<Date> = balances.iter().map(|(day, _)| *day).collect();
    assert_eq!(
        dates,
        [
            date(2026, 1, 15),
            date(2026, 2, 1),
            date(2026, 3, 1),
            date(2026, 4, 1),
            date(2026, 4, 20)
        ]
    );
    assert!(balances.windows(2).all(|pair| pair[1].1 <= pair[0].1));

    Ok(())
}

#[laravel::test]
async fn a_start_today_writes_one_balance_and_a_future_one_none(app: Application) -> laravel::Result<()> {
    let account = loan_on(&app, "2026-03-15").await?;
    let future = create!(Account::factory().real_estate() { user_id: account.user_id }).await?;

    historical_balances::generate(&account, line(date(2026, 3, 15), 20_000_000, 20_000_000), None, None).await?;
    historical_balances::generate(&future, line(date(2026, 4, 15), 20_000_000, 20_000_000), None, None).await?;

    assert_eq!(balances_of(&account).await?, [(date(2026, 3, 15), 20_000_000)]);
    assert!(balances_of(&future).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_existing_balance_is_overwritten(app: Application) -> laravel::Result<()> {
    let account = loan_on(&app, "2026-03-15").await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: date(2026, 3, 15),
        balance: 99_999_999_i64
    })
    .await?;

    historical_balances::generate(&account, line(date(2026, 2, 1), 15_000_000, 12_000_000), None, None).await?;

    assert_eq!(
        balances_of(&account).await?.last(),
        Some(&(date(2026, 3, 15), 12_000_000))
    );

    Ok(())
}

#[laravel::test]
async fn a_range_writes_only_its_part_of_the_line(app: Application) -> laravel::Result<()> {
    let account = loan_on(&app, "2026-06-15").await?;
    let full = create!(Account::factory().real_estate() { user_id: account.user_id }).await?;
    let property = line(date(2024, 1, 15), 10_000_000, 16_000_000);

    historical_balances::generate(&account, property, None, Some(Moment::midnight(date(2025, 5, 31), 0))).await?;
    historical_balances::generate(&account, property, Some(Moment::midnight(date(2025, 6, 1), 0)), None).await?;
    historical_balances::generate(&full, property, None, None).await?;

    assert_eq!(balances_of(&account).await?, balances_of(&full).await?);

    Ok(())
}

#[laravel::test]
async fn the_job_writes_the_older_part_of_the_history(app: Application) -> laravel::Result<()> {
    let account = loan_on(&app, "2026-06-15").await?;

    GenerateHistoricalLoanBalancesJob {
        account: account.clone(),
        original_amount: 15_000_000,
        start_date: date(2024, 1, 15),
        current_balance: 9_000_000,
        from: date(2024, 1, 15),
        to: date(2025, 5, 31),
    }
    .dispatch()
    .await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.first(), Some(&(date(2024, 1, 15), 15_000_000)));
    assert_eq!(balances.last().map(|(day, _)| *day), Some(date(2025, 5, 1)));

    Ok(())
}

#[laravel::test]
async fn a_property_keeping_or_losing_value_draws_a_flat_or_falling_line(app: Application) -> laravel::Result<()> {
    let flat = loan_on(&app, "2026-06-01").await?;
    let falling = create!(Account::factory().real_estate() { user_id: flat.user_id }).await?;

    historical_balances::generate(&flat, line(date(2026, 1, 1), 50_000_000, 50_000_000), None, None).await?;
    historical_balances::generate(&falling, line(date(2026, 1, 1), 30_000_000, 27_000_000), None, None).await?;

    assert!(
        balances_of(&flat)
            .await?
            .iter()
            .all(|(_, balance)| *balance == 50_000_000)
    );
    let falling = balances_of(&falling).await?;
    assert_eq!(falling.first().map(|(_, balance)| *balance), Some(30_000_000));
    assert_eq!(falling.last().map(|(_, balance)| *balance), Some(27_000_000));
    assert!(falling.windows(2).all(|pair| pair[1].1 <= pair[0].1));

    Ok(())
}
