//! `App\Services\LoanAmortizationService` against recorded balances, ported from
//! `tests/Feature/LoanTest.php`.

use app::models::{Account, AccountBalance, LoanDetail};
use app::services::loan_amortization;
use app::support::dates::add_months_overflowing;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

async fn loan_started(months_ago: i32, term_months: i32) -> laravel::Result<LoanDetail> {
    let account = Account::factory().loan().create().await?;

    create!(LoanDetail::factory() {
        account_id: account.id,
        start_date: add_months_overflowing(laravel::time::today(), -months_ago),
        loan_term_months: term_months,
        annual_interest_rate: "3.5".parse::<Decimal>()?,
        original_amount: 20_000_000_i64,
    })
    .await
}

async fn record_balance(detail: &LoanDetail, day: Date, balance: i64) -> laravel::Result<()> {
    create!(AccountBalance {
        account_id: detail.account_id,
        balance_date: day,
        balance: balance
    })
    .await?;

    Ok(())
}

fn last_month() -> Date {
    add_months_overflowing(laravel::time::today().first_of_month(), -1)
}

#[laravel::test]
async fn the_months_left_count_from_the_start(_app: Application) -> laravel::Result<()> {
    let detail = loan_started(24, 360).await?;

    assert_eq!(
        loan_amortization::remaining_months(&detail, laravel::time::today()),
        336
    );

    Ok(())
}

#[laravel::test]
async fn no_months_are_left_past_the_term(_app: Application) -> laravel::Result<()> {
    let detail = loan_started(400, 360).await?;

    assert_eq!(loan_amortization::remaining_months(&detail, laravel::time::today()), 0);

    Ok(())
}

#[laravel::test]
async fn the_balance_follows_the_schedule_without_recorded_balances(_app: Application) -> laravel::Result<()> {
    let today = laravel::time::today();

    let balance = loan_amortization::balance_at(&loan_started(12, 360).await?, today).await?;
    assert!((19_500_000..19_800_000).contains(&balance));
    assert_eq!(
        loan_amortization::balance_at(&loan_started(-6, 360).await?, today).await?,
        20_000_000
    );
    assert_eq!(
        loan_amortization::balance_at(&loan_started(400, 360).await?, today).await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn the_balance_is_projected_from_the_last_one_recorded(_app: Application) -> laravel::Result<()> {
    let detail = create!(LoanDetail::factory() {
        start_date: add_months_overflowing(laravel::time::today(), -138),
        loan_term_months: 333_i32,
        annual_interest_rate: "4.110".parse::<Decimal>()?,
        original_amount: 7_991_346_i64,
    })
    .await?;
    record_balance(&detail, last_month(), 4_489_670).await?;

    let balance = loan_amortization::balance_at(&detail, laravel::time::today()).await?;

    assert!((4_400_000..4_489_670).contains(&balance));

    Ok(())
}

#[laravel::test]
async fn a_balance_recorded_this_month_is_the_balance(_app: Application) -> laravel::Result<()> {
    let detail = loan_started(12, 360).await?;
    record_balance(&detail, laravel::time::today().first_of_month(), 19_500_000).await?;

    assert_eq!(
        loan_amortization::balance_at(&detail, laravel::time::today()).await?,
        19_500_000
    );

    Ok(())
}

#[laravel::test]
async fn the_projection_starts_from_the_last_recorded_balance(_app: Application) -> laravel::Result<()> {
    let detail = loan_started(12, 360).await?;
    record_balance(&detail, last_month(), 19_700_000).await?;

    let projection: Vec<i64> = loan_amortization::projection(&detail, laravel::time::today(), 6)
        .await?
        .into_values()
        .collect();

    assert_eq!(projection.len(), 6);
    assert!(projection.first().is_some_and(|first| *first < 19_700_000));
    assert!(projection.windows(2).all(|pair| pair[1] < pair[0]));

    Ok(())
}
