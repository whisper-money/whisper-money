//! `forecast:backtest`, ported from `tests/Feature/Forecast/ForecastBacktestCommandTest.php`.
//!
//! A user as steady as a clock: 2,000 of salary on the 25th and 500 of groceries every month since
//! January 2026, with the balance noted at each month end (1,000 at the end of 2025, 1,500 more
//! every month). Today is 15 Nov 2026, so the last complete month is October. The forecast knows
//! exactly what will happen; a flat balance misses 1,500 a month.

use std::collections::HashMap;

use app::enums::{AccountType, CategoryType};
use app::models::{Account, AccountBalance, Budget, Category, ForecastItem, Transaction, User};
use app::services::forecast::backtest::observer::cutoffs;
use app::services::forecast::backtest::report::Report;
use app::services::forecast::backtest::run::{Options, measure, read_only};
use app::services::forecast::backtest::{Observation, WriteRefused, series};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

fn today(app: &Application) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);

    Ok(())
}

async fn category(user: &User, kind: CategoryType, name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: kind, name: name }).await
}

/// `backtestSteadyAccount()`.
async fn steady_account(user: &User, name: &str, first_month: &str) -> laravel::Result<Account> {
    let account = create!(Account::factory() {
        user_id: user.id,
        name: name,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    let salary = category(user, CategoryType::Income, "Salary").await?;
    let groceries = category(user, CategoryType::Expense, "Groceries").await?;
    let first = day(&format!("{first_month}-01"));
    let mut balance = 100_000;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: first.yesterday()?,
        balance,
    })
    .await?;

    let mut month = first;
    while month < day("2026-11-01") {
        charge(&account, month.with().day(25).build()?, 200_000, "PAYROLL", &salary).await?;

        // Twenty small purchases in the months the cohort counts, one big one before.
        let purchases: i64 = if month >= day("2026-08-01") { 20 } else { 1 };
        for index in 1..=purchases {
            let on = month.with().day(i8::try_from(1 + index)?).build()?;
            charge(&account, on, -(50_000 / purchases), "SUPERMARKET", &groceries).await?;
        }

        balance += 150_000;
        create!(AccountBalance::factory() {
            account_id: account.id,
            balance_date: month.last_of_month(),
            balance,
        })
        .await?;
        month = month.first_of_month().saturating_add(laravel::time::ToSpan::months(1));
    }

    Ok(account)
}

async fn charge(
    account: &Account,
    on: Date,
    amount: i64,
    description: &str,
    category: &Category,
) -> laravel::Result<()> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: Some(category.id),
        description: description,
        transaction_date: on,
        amount,
        currency_code: &account.currency_code,
    })
    .await?;

    Ok(())
}

async fn steady_saver() -> laravel::Result<(User, Account)> {
    let user = create!(User::factory() { currency_code: "EUR", name: "Steady Saver" }).await?;
    let checking = steady_account(&user, "Steady checking", "2026-01").await?;

    Ok((user, checking))
}

const FAST: &str = "forecast:backtest --cutoffs 1 --min-count 1 --min-users 1";

/// The report's cells by row title and months (`backtestRows()`).
fn rows(output: &str) -> HashMap<String, Vec<String>> {
    output
        .lines()
        .filter_map(|line| {
            let cells: Vec<String> = line
                .split('|')
                .map(|cell| cell.trim().to_owned())
                .filter(|cell| !cell.is_empty())
                .collect();

            (cells.len() >= 6 && cells[1].parse::<f64>().is_ok())
                .then(|| (format!("{} @ {}", cells[0], cells[1]), cells[2..].to_vec()))
        })
        .collect()
}

fn cells(row: &[&str]) -> Vec<String> {
    row.iter().map(ToString::to_string).collect()
}

#[test]
fn it_picks_for_each_horizon_the_latest_cutoffs_that_already_have_that_many_months_of_actuals_after_them() {
    let today = day("2026-11-15");
    let one = cutoffs(today, 1);

    assert_eq!(
        one.iter()
            .map(|(date, horizons)| (date.to_string(), horizons.clone()))
            .collect::<Vec<_>>(),
        [
            ("2026-05-01".to_owned(), vec![6]),
            ("2026-08-01".to_owned(), vec![3]),
            ("2026-10-01".to_owned(), vec![1]),
        ]
    );
    let six = cutoffs(today, 6);
    assert_eq!(six.len(), 11);
    assert_eq!(six[&day("2026-05-01")], vec![1, 3, 6]);
    assert_eq!(six.keys().next().expect("a cut-off").to_string(), "2025-12-01");
}

#[laravel::test]
async fn it_measures_the_forecast_against_what_happened_next_to_a_flat_balance_and_the_average_net_flow(
    app: Application,
) -> laravel::Result<()> {
    today(&app)?;
    steady_saver().await?;

    let result = app.command(FAST).await;
    result.assert_successful();
    let output = result.output();
    let rows = rows(output);
    let row = |series: &str, months: u8| rows[&format!("{series} @ {months}")].clone();

    result
        .assert_output_contains("Eligible users: 1 (1 active and well kept; left out: 0 who already set up a forecast, 0 with a budget created after the first cut-off)")
        .assert_output_contains("Cut-offs: 3, from 2026-05-01 to 2026-10-01; actuals up to 2026-10-31")
        .assert_output_contains("Baselines: a flat balance and the 3-month average net flow");
    // One cut-off per horizon: 1 Oct, 1 Aug and 1 May.
    // N, median |error|, p10 and p90 of actual / forecast, actual above the forecast, inside the band.
    assert_eq!(
        row(series::ACCOUNT, 1),
        cells(&["1", "0.0 %", "1.00", "1.00", "0.0 %", "100.0 %"])
    );
    assert_eq!(
        row(series::ACCOUNT, 6),
        cells(&["1", "0.0 %", "1.00", "1.00", "0.0 %", "100.0 %"])
    );
    // A flat balance misses 1,500 a month: 1,500 out of 16,000 after one month, 9,000 after six.
    assert_eq!(
        row(series::ACCOUNT_FLAT, 1),
        cells(&["1", "9.4 %", "1.10", "1.10", "100.0 %", "–"])
    );
    assert_eq!(
        row(series::ACCOUNT_FLAT, 3),
        cells(&["1", "28.1 %", "1.39", "1.39", "100.0 %", "–"])
    );
    assert_eq!(
        row(series::ACCOUNT_FLAT, 6),
        cells(&["1", "56.3 %", "2.29", "2.29", "100.0 %", "–"])
    );
    assert_eq!(
        row(series::ACCOUNT_NET_FLOW, 6),
        cells(&["1", "0.0 %", "1.00", "1.00", "0.0 %", "–"])
    );
    assert_eq!(
        row(series::TOTAL, 3),
        cells(&["1", "0.0 %", "1.00", "1.00", "0.0 %", "100.0 %"])
    );
    // N, median |error|, WAPE, p10, p90, actual above, inside the band, the band that would hold 80 %.
    assert_eq!(
        row(series::INCOME_CATEGORY, 1),
        cells(&["1", "0.0 %", "0.0 %", "1.00", "1.00", "0.0 %", "100.0 %", "±0.0 %"])
    );
    assert_eq!(
        row(series::EXPENSE_MONTH, 6),
        cells(&["1", "0.0 %", "0.0 %", "1.00", "1.00", "0.0 %", "100.0 %", "±0.0 %"])
    );

    Ok(())
}

#[laravel::test]
async fn it_leaves_out_users_with_too_little_history_who_set_up_a_forecast_or_whose_budgets_came_after_the_first_cutoff(
    app: Application,
) -> laravel::Result<()> {
    today(&app)?;
    steady_saver().await?;
    let newcomer = create!(User::factory() {}).await?;
    steady_account(&newcomer, "Young account", "2026-08").await?;
    let planner = create!(User::factory() {}).await?;
    let planned = steady_account(&planner, "Planned account", "2026-01").await?;
    create!(ForecastItem::factory().amount(-10_000) { user_id: planner.id, account_id: planned.id }).await?;
    let budgeter = create!(User::factory() {}).await?;
    steady_account(&budgeter, "Budgeted account", "2026-01").await?;
    create!(Budget::factory() {
        user_id: budgeter.id,
        created_at: Some("2026-09-01T10:00:00Z".parse::<Timestamp>()?),
    })
    .await?;

    app.command(FAST).await.assert_output_contains(
        "Eligible users: 1 (3 active and well kept; left out: 1 who already set up a forecast, 1 with a budget created after the first cut-off)",
    );

    Ok(())
}

#[laravel::test]
async fn it_prints_aggregate_figures_only_nothing_that_tells_a_user_apart(app: Application) -> laravel::Result<()> {
    today(&app)?;
    let (user, checking) = steady_saver().await?;

    let result = app.command(FAST).await;
    for private in [
        user.id.to_string(),
        user.email.clone(),
        user.name.clone(),
        checking.id.to_string(),
        checking.name.clone(),
        "Salary".to_owned(),
        "Groceries".to_owned(),
        "PAYROLL".to_owned(),
        "SUPERMARKET".to_owned(),
        "1600000".to_owned(),
        "16,000".to_owned(),
    ] {
        result.assert_output_missing(&private);
    }

    Ok(())
}

#[laravel::test]
async fn it_writes_nothing_and_stops_any_statement_that_would(app: Application) -> laravel::Result<()> {
    today(&app)?;
    steady_saver().await?;
    let tables = [
        "forecast_items",
        "forecast_snapshots",
        "forecast_alerts",
        "forecast_account_settings",
        "forecast_estimate_adjustments",
        "jobs",
        "cache",
    ];
    let count = |table: &'static str| async move { db::table(table).count().await };
    let mut before = Vec::new();
    for table in tables {
        before.push(count(table).await?);
    }

    app.command(FAST).await.assert_successful();

    let mut after = Vec::new();
    for table in tables {
        after.push(count(table).await?);
    }
    assert_eq!(after, before);

    // The tripwire the command installs stops a write before it reaches the database.
    let _in_memory = read_only();
    let error = db::query!("DELETE FROM forecast_dismissals")
        .statement()
        .await
        .expect_err("a refused write");
    assert!(error.is::<WriteRefused>(), "{error}");
    assert_eq!(
        error.to_string(),
        "forecast:backtest only reads: a delete statement was stopped before it ran."
    );
    db::query!("SELECT 1 AS one").select_as::<One>().await?;

    Ok(())
}

/// The `database` cache over a table that isn't there: whatever read or wrote it would fail.
fn app_with_a_broken_cache() -> Application {
    app::testing::configure()
        .with_env("CACHE_STORE", "database")
        .with_env("DB_CACHE_TABLE", "missing_cache")
        .create()
}

/// PHP keeps the cache in memory while it measures; here nothing the backtest runs touches it.
#[laravel::test(app = app_with_a_broken_cache)]
async fn it_measures_without_the_cache(app: Application) -> laravel::Result<()> {
    today(&app)?;
    steady_saver().await?;

    app.command(FAST)
        .await
        .assert_successful()
        .assert_output_contains("Spaces measured: 1 of 1");

    Ok(())
}

#[derive(db::FromRow)]
struct One {
    #[allow(dead_code, reason = "only read for the query to run")]
    one: i64,
}

#[laravel::test]
async fn it_prints_only_counts_for_a_small_cohort_leaves_out_rows_with_few_observations_and_fails_when_a_space_could_not_be_measured(
    app: Application,
) -> laravel::Result<()> {
    today(&app)?;
    steady_saver().await?;

    app.command("forecast:backtest --cutoffs 1")
        .await
        .assert_output_contains("Too few eligible users")
        .assert_output_missing(series::ACCOUNT);

    let result = app
        .command("forecast:backtest --cutoffs 6 --min-count 3 --min-users 1")
        .await;
    let rows = rows(result.output());
    assert!(rows.contains_key(&format!("{} @ 1", series::ACCOUNT)));
    assert!(!rows.contains_key(&format!("{} @ 6", series::ACCOUNT)));

    let options = Options {
        cutoffs: 1,
        min_categorised: 90.0,
        min_users: 1,
    };
    let outcome = measure(&options, |_, _, _, _| async {
        Err(laravel::Error::msg("a message about someone"))
    })
    .await?;
    assert_eq!(outcome.spaces, 1);
    assert_eq!(outcome.failures.values().sum::<usize>(), 1);
    assert!(!format!("{:?}", outcome.failures).contains("a message about someone"));

    let refused = measure(&options, |_, _, _, _| async {
        Err(WriteRefused::for_statement("insert into x").into())
    })
    .await;
    assert!(refused.is_err_and(|error| error.is::<WriteRefused>()));

    Ok(())
}

fn observation(series: &'static str, forecast: i64, actual: i64, band: i64) -> Observation {
    Observation {
        series,
        horizon: 1,
        forecast,
        actual,
        band: Some(band),
        floor: 10_000,
    }
}

#[test]
fn it_reports_the_median_error_the_spread_of_actual_over_forecast_the_band_and_the_weighted_error() {
    let mut report = Report::default();
    report.add(vec![
        observation(series::ACCOUNT, 100_000, 110_000, 5_000),
        observation(series::ACCOUNT, 100_000, 90_000, 20_000),
        observation(series::ACCOUNT, 100_000, 100_000, 0),
        // Too small to divide by, either way: counted in the band and the weighted error only.
        observation(series::ACCOUNT, 5_000, 2_000, 1_000),
    ]);

    let row = &report.rows(&[series::ACCOUNT], 1)[0];
    let near = |value: Option<f64>, expected: f64| {
        assert!(
            (value.expect("a figure") - expected).abs() < 1e-9,
            "{value:?} is not {expected}"
        );
    };

    assert_eq!(row.count, 4);
    near(row.median_error, 1.0 / 11.0);
    near(row.p10, 0.92);
    near(row.p90, 1.08);
    near(row.inside_band, 0.5);
    assert!((row.above - 0.25).abs() < f64::EPSILON);
    near(row.band_for_80, 0.1);
    near(row.weighted_error, 23_000.0 / 302_000.0);
}
