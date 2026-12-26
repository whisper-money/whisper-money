//! `App\Services\NetWorthCalculator`, `NetWorthAnalyticsService` and the dashboard's net worth and
//! balance evolution endpoints, ported from `tests/Feature/NetWorthCalculatorDefaultsTest.php`,
//! `DashboardNetWorthHistoryTest.php` and `DashboardAnalyticsTest.php`.

use app::enums::AccountType;
use app::models::{
    Account, AccountBalance, ExchangeRate, LoanDetail, RealEstateDetail, Transaction, User, UserSetting,
};
use app::services::net_worth;
use app::services::period::Period;
use laravel::http::client;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::support::QueryLog;

async fn account_of(user: &User, r#type: AccountType, currency_code: &str) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type, currency_code }).await
}

async fn balance(account: &Account, balance_date: Date, balance: i64) -> laravel::Result<()> {
    create!(AccountBalance::factory() { account_id: account.id, balance_date, balance }).await?;

    Ok(())
}

async fn usd_user() -> laravel::Result<User> {
    create!(User::factory() { currency_code: "USD", timezone: "UTC" }).await
}

#[laravel::test]
async fn a_user_with_no_settings_row_keeps_loans_and_real_estate_out_of_net_worth(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    assert_eq!(
        net_worth::excluded_types_for(&user).await?,
        [AccountType::Loan, AccountType::RealEstate]
    );

    Ok(())
}

#[laravel::test]
async fn a_user_who_opted_both_in_keeps_loans_and_real_estate_in_net_worth(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    create!(UserSetting::factory() {
        user_id: user.id,
        include_loans_in_net_worth_chart: true,
        include_real_estate_in_net_worth_chart: true,
    })
    .await?;

    assert!(net_worth::excluded_types_for(&user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn it_keeps_every_period_an_integer_for_the_api_and_mcp_readers(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = usd_user().await?;
    let account = account_of(&user, AccountType::Checking, "USD").await?;
    balance(&account, date(2026, 11, 24), 250_000).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        transaction_date: date(2026, 6, 10),
        amount: 100_000_i64,
    })
    .await?;

    let year = Period::new(date(2025, 11, 1), date(2026, 11, 24));
    for daily in [false, true] {
        let evolution = net_worth::evolution(&user, year, daily, false).await?;
        let points = evolution["data"].as_array().expect("the points");

        assert!(!points.is_empty());
        assert!(points.iter().all(|point| point[account.id.to_string()].is_i64()));
    }

    Ok(())
}

#[laravel::test]
async fn net_worth_counts_loans_and_real_estate_only_once_opted_in(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = usd_user().await?;
    for (r#type, amount) in [
        (AccountType::Checking, 100_000),
        (AccountType::Loan, 40_000),
        (AccountType::RealEstate, 500_000),
        (AccountType::CreditCard, 30_000),
    ] {
        let account = account_of(&user, r#type, "USD").await?;
        balance(&account, date(2026, 3, 10), amount).await?;
    }
    let range = "/api/dashboard/net-worth?from=2026-03-01&to=2026-03-31";

    app.get(range)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_exact_json(json!({ "current": 100_000, "previous": 0, "currency_code": "USD" }));

    create!(UserSetting::factory() {
        user_id: user.id,
        include_loans_in_net_worth_chart: true,
        include_real_estate_in_net_worth_chart: true,
    })
    .await?;

    app.get(range)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("current", 560_000);

    Ok(())
}

#[laravel::test]
async fn an_archived_account_leaves_the_net_worth_from_the_moment_it_was_archived(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let user = usd_user().await?;
    let archived_at: Timestamp = "2026-03-20T10:00:00Z".parse()?;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Savings,
        currency_code: "USD",
        archived_at,
    })
    .await?;
    balance(&account, date(2026, 1, 15), 80_000).await?;

    // The previous period of 1–31 March ends on the last microsecond of February, before the archive.
    app.get("/api/dashboard/net-worth?from=2026-03-01&to=2026-03-31")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("current", 0)
        .assert_json_path("previous", 80_000);

    Ok(())
}

#[laravel::test]
async fn the_range_is_required_and_must_be_dates(app: Application) -> laravel::Result<()> {
    let user = usd_user().await?;

    app.get("/api/dashboard/net-worth-evolution?to=someday")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_unprocessable()
        .assert_json_path("errors.from.0", "The from field is required.")
        .assert_json_path("errors.to.0", "The to field must be a valid date.");

    Ok(())
}

#[laravel::test]
async fn the_evolution_reads_null_before_anything_is_known_and_keeps_the_original_amount(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let user = usd_user().await?;
    let account = account_of(&user, AccountType::Investment, "EUR").await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: date(2026, 2, 28),
        balance: 90_000_i64,
        invested_amount: Some(70_000_i64),
    })
    .await?;
    create!(ExchangeRate::factory() { base_currency: "usd", date: date(2026, 2, 28), rates: json!({ "eur": 0.9 }) })
        .await?;
    let id = account.id.to_string();

    let response = app
        .get("/api/dashboard/net-worth-evolution?from=2026-01-01&to=2026-02-28")
        .acting_as(&user)
        .await;
    let evolution = response.assert_ok().json();

    assert_eq!(evolution["data"][0][&id], Value::Null);
    assert_eq!(evolution["data"][0][format!("{id}_invested")], Value::Null);
    assert_eq!(evolution["data"][1]["month"], "2026-02");
    assert_eq!(evolution["data"][1][&id], 100_000);
    assert_eq!(
        evolution["data"][1][format!("{id}_original")],
        json!({ "amount": 90_000, "currency_code": "EUR" })
    );
    assert_eq!(evolution["data"][1][format!("{id}_invested")], 70_000);
    assert_eq!(evolution["accounts"][&id]["invested_amount"], 70_000);
    assert_eq!(evolution["accounts"][&id]["archived_at"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn another_users_balance_evolution_is_forbidden(app: Application) -> laravel::Result<()> {
    let user = usd_user().await?;
    let others = account_of(&usd_user().await?, AccountType::Checking, "USD").await?;

    for path in ["balance-evolution", "daily-balance-evolution"] {
        app.get(format!("/api/dashboard/account/{}/{path}", others.id))
            .acting_as(&user)
            .header("Accept", "application/json")
            .await
            .assert_forbidden();
    }

    Ok(())
}

#[laravel::test]
async fn a_foreign_account_gets_its_figures_in_the_users_currency_too(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = usd_user().await?;
    let account = account_of(&user, AccountType::Checking, "EUR").await?;
    balance(&account, date(2026, 2, 10), 90_000).await?;
    create!(ExchangeRate::factory() { base_currency: "usd", date: date(2026, 2, 11), rates: json!({ "eur": 0.9 }) })
        .await?;

    app.get(format!(
        "/api/dashboard/account/{}/daily-balance-evolution?from=2026-02-11&to=2026-02-11",
        account.id
    ))
    .acting_as(&user)
    .await
    .assert_ok()
    .assert_exact_json(json!({
        "data": [{ "date": "2026-02-11", "timestamp": 1_770_854_399, "value": 90_000, "display_value": 100_000 }],
        "account": { "id": account.id, "name": account.name, "type": "checking", "currency_code": "EUR" },
        "display_currency_code": "USD",
    }));

    Ok(())
}

#[laravel::test]
async fn a_property_projects_its_value_and_its_mortgage(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    app.travel_to("2026-03-15T12:00:00Z".parse::<Timestamp>()?);
    let user = usd_user().await?;
    let loan = account_of(&user, AccountType::Loan, "USD").await?;
    create!(LoanDetail::factory() {
        account_id: loan.id,
        annual_interest_rate: "3.000".parse::<Decimal>()?,
        loan_term_months: 360,
        start_date: date(2020, 1, 1),
        original_amount: 30_000_000_i64,
    })
    .await?;
    balance(&loan, date(2026, 3, 1), 20_000_000).await?;
    let property = account_of(&user, AccountType::RealEstate, "USD").await?;
    create!(RealEstateDetail::factory().with_linked_loan(&loan) {
        account_id: property.id,
        revaluation_percentage: Some("12.00".parse::<Decimal>()?),
    })
    .await?;
    balance(&property, date(2026, 3, 1), 40_000_000).await?;

    let response = app
        .get(format!(
            "/api/dashboard/account/{}/balance-evolution?from=2026-03-01&to=2026-03-31",
            property.id
        ))
        .acting_as(&user)
        .await;
    let data = response.assert_ok().json()["data"].clone();

    assert_eq!(data.as_array().map(Vec::len), Some(13));
    assert_eq!(data[0]["mortgage_balance"], 20_000_000);
    assert_eq!(data[1]["month"], "2026-04");
    assert_eq!(data[1]["projected"], true);
    assert_eq!(data[1]["value"], 40_400_000);
    assert!(
        data[1]["mortgage_balance"]
            .as_i64()
            .is_some_and(|balance| balance < 20_000_000)
    );

    Ok(())
}

#[laravel::test]
async fn a_loan_projection_dates_its_months_as_carbon_does_on_the_31st(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    app.travel_to("2026-01-31T12:00:00Z".parse::<Timestamp>()?);
    let user = usd_user().await?;
    let loan = account_of(&user, AccountType::Loan, "USD").await?;
    create!(LoanDetail::factory() {
        account_id: loan.id,
        annual_interest_rate: "3.000".parse::<Decimal>()?,
        loan_term_months: 360,
        start_date: date(2020, 1, 1),
        original_amount: 30_000_000_i64,
    })
    .await?;
    balance(&loan, date(2026, 1, 31), 20_000_000).await?;

    let response = app
        .get(format!(
            "/api/dashboard/account/{}/balance-evolution?from=2026-01-01&to=2026-01-31",
            loan.id
        ))
        .acting_as(&user)
        .await;
    let months: Vec<String> = response.assert_ok().json()["data"]
        .as_array()
        .expect("the points")
        .iter()
        .map(|point| point["month"].as_str().unwrap_or_default().to_owned())
        .collect();

    // `createFromFormat('Y-m', '2026-02')` on the 31st reads 31 February, that is 3 March.
    assert_eq!(&months[..4], ["2026-01", "2026-03", "2026-03", "2026-05"]);

    Ok(())
}

#[laravel::test]
async fn the_daily_evolution_drops_an_account_on_the_day_it_was_archived(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = usd_user().await?;
    let archived_at: Timestamp = "2026-03-12T03:51:35Z".parse()?;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "USD",
        archived_at,
    })
    .await?;
    balance(&account, date(2026, 3, 1), 44_000).await?;

    let response = app
        .get("/api/dashboard/net-worth-daily-evolution?from=2026-03-11&to=2026-03-12")
        .acting_as(&user)
        .await;
    let data = response.assert_ok().json()["data"].clone();

    assert_eq!(data[0][account.id.to_string()], 44_000);
    assert_eq!(data[1][account.id.to_string()], Value::Null);

    Ok(())
}

fn reads_of(queries: &[String], table: &str) -> usize {
    queries
        .iter()
        .filter(|sql| sql.to_lowercase().starts_with("select") && sql.contains(table))
        .count()
}

#[laravel::test]
async fn net_worth_reads_balances_a_fixed_number_of_times_whatever_the_accounts(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-10-30T12:00:00Z".parse::<Timestamp>()?);
    let user = usd_user().await?;
    for _ in 0..6 {
        let account = account_of(&user, AccountType::Checking, "USD").await?;
        balance(&account, date(2026, 10, 30), 100_000).await?;
        balance(&account, date(2026, 9, 30), 90_000).await?;
    }
    let log = QueryLog::start();

    app.get("/api/dashboard/net-worth?from=2026-10-01&to=2026-10-30")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "current": 600_000, "previous": 540_000, "currency_code": "USD" }));

    let queries = log.take();
    let reads = reads_of(&queries, "account_balances");
    assert!((1..=3).contains(&reads), "{reads}: {queries:#?}");

    Ok(())
}

#[laravel::test]
async fn net_worth_evolution_reads_the_ranges_exchange_rates_once(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = usd_user().await?;
    let savings = account_of(&user, AccountType::Savings, "EUR").await?;
    let first = date(2025, 10, 1);
    for month in 0..12 {
        let day = first.saturating_add(month.months()).last_of_month();
        balance(&savings, day, 100_000).await?;
        create!(ExchangeRate::factory() { base_currency: "usd", date: day, rates: json!({ "eur": 0.90 }) }).await?;
    }
    let log = QueryLog::start();

    let response = app
        .get("/api/dashboard/net-worth-evolution?from=2025-10-01&to=2026-09-30")
        .acting_as(&user)
        .await;

    response.assert_ok();
    assert_eq!(response.json()["data"].as_array().map(Vec::len), Some(12));
    let queries = log.take();
    assert_eq!(reads_of(&queries, "exchange_rates"), 1, "{queries:#?}");
    http.assert_nothing_sent();

    Ok(())
}
