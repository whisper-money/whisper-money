//! What the forecast review shows (`App\Services\Forecast\ForecastReviewPresenter`), ported from the
//! in-process tests of `tests/Feature/Forecast/ForecastReviewTest.php`: the review data, step 1
//! and the uncategorized notice. The tests that post answers or open the page go through HTTP and
//! are ported with the controllers.

use app::enums::{AccountType, CategoryType};
use app::models::{Account, AccountBalance, Category, ExchangeRate, Transaction, User};
use app::services::forecast::calendar::add_months;
use app::services::forecast::review;
use laravel::http::client;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    checking: Account,
    savings: Account,
    salary: Category,
}

async fn category_named(user: &User, kind: CategoryType, name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: kind, name: name }).await
}

async fn account_of(user: &User, kind: AccountType, name: Option<&str>, currency: &str) -> laravel::Result<Account> {
    match name {
        Some(name) => {
            create!(Account::factory() { user_id: user.id, r#type: kind, name: name, currency_code: currency }).await
        }
        None => create!(Account::factory() { user_id: user.id, r#type: kind, currency_code: currency }).await,
    }
}

/// A EUR user as `User::factory()->create(['currency_code' => 'EUR'])`, read back for its space.
async fn eur_user() -> laravel::Result<User> {
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    // The personal space is provisioned after the insert: read the row back.

    Ok(User::find(user.id).await?.expect("the user"))
}

/// `forecastCharge()`.
async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: Option<&Category>,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

/// `forecastMonthlyCharges()` with one description for every month.
async fn monthly(
    account: &Account,
    first: &str,
    months: i32,
    amount: i64,
    description: &str,
    category: Option<&Category>,
) -> laravel::Result<()> {
    monthly_described(account, first, months, amount, |_| description.to_owned(), category).await
}

/// `forecastMonthlyCharges()` with a description per month.
async fn monthly_described(
    account: &Account,
    first: &str,
    months: i32,
    amount: i64,
    description: impl Fn(i32) -> String,
    category: Option<&Category>,
) -> laravel::Result<()> {
    for index in 0..months {
        charge(
            account,
            &add_months(day(first), index).to_string(),
            amount,
            &description(index),
            category,
        )
        .await?;
    }

    Ok(())
}

/// `beforeEach()`: it is 2026-11-26. A checking account paid a salary on the 28th, charged rent on
/// the 1st and a streaming service and a restaurant on the 15th and 16th for the last 12 months,
/// and moved 500 EUR to savings on the 2nd; a home insurance is charged once a year in June.
async fn world(app: &Application) -> laravel::Result<World> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let checking = account_of(&user, AccountType::Checking, Some("Checking"), "EUR").await?;
    let savings = account_of(&user, AccountType::Savings, Some("Savings"), "EUR").await?;
    create!(AccountBalance::factory() {
        account_id: checking.id,
        balance_date: day("2026-11-20"),
        balance: 300_000_i64,
    })
    .await?;

    let salary = category_named(&user, CategoryType::Income, "Salary").await?;
    let housing = category_named(&user, CategoryType::Expense, "Housing").await?;
    let leisure = category_named(&user, CategoryType::Expense, "Leisure").await?;

    monthly(&checking, "2025-11-28", 12, 250_000, "NOMINA ACME SL", Some(&salary)).await?;
    monthly(
        &checking,
        "2025-12-01",
        12,
        -85_000,
        "ALQUILER PISO CENTRO",
        Some(&housing),
    )
    .await?;
    monthly(&checking, "2025-12-15", 12, -1299, "NETFLIX COM", Some(&leisure)).await?;
    monthly(
        &checking,
        "2025-12-16",
        12,
        -4701,
        "RESTAURANTE EL PUERTO",
        Some(&leisure),
    )
    .await?;
    monthly(&checking, "2026-08-02", 4, -50_000, "TRASPASO AHORRO", None).await?;
    monthly(&savings, "2026-08-02", 4, 50_000, "TRASPASO AHORRO", None).await?;
    charge(&checking, "2025-06-10", -32_000, "MAPFRE SEGURO HOGAR POLIZA", None).await?;
    charge(&checking, "2026-06-08", -34_500, "MAPFRE SEGURO HOGAR POLIZA", None).await?;

    Ok(World {
        user,
        checking,
        savings,
        salary,
    })
}

/// `reviewData()`.
async fn review_data(user: &User, account_id: Option<Uuid>) -> laravel::Result<Value> {
    review::present(user, user.current_space_id.expect("a current space"), account_id).await
}

/// `reviewRows()`: the rows of one side of step 1, as (name, amount, basis).
fn review_rows(review: &Value, side: &str) -> Vec<(Option<String>, i64, String)> {
    review["estimates"][side]
        .as_array()
        .expect("a side of rows")
        .iter()
        .map(|row| {
            (
                row["name"].as_str().map(str::to_owned),
                row["amount"].as_i64().expect("an amount"),
                row["basis"].as_str().expect("a basis").to_owned(),
            )
        })
        .collect()
}

fn row(name: Option<&str>, amount: i64, basis: &str) -> (Option<String>, i64, String) {
    (name.map(str::to_owned), amount, basis.to_owned())
}

fn ids_of(accounts: &Value) -> Vec<String> {
    let mut ids: Vec<String> = accounts
        .as_array()
        .expect("accounts")
        .iter()
        .map(|account| account["id"].as_str().expect("an id").to_owned())
        .collect();
    ids.sort();

    ids
}

// ---------------------------------------------------------------------------------------------
// the review data
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_review_data_shows_the_charges_a_yearly_suggestion_stands_on(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;

    let review = review_data(&world.user, None).await?;
    let insurance = &review["annual"][0];

    assert_eq!(insurance["accountName"], "Checking");
    assert_eq!(
        insurance["evidence"],
        json!([
            { "date": "2025-06-10", "amount": -32_000 },
            { "date": "2026-06-08", "amount": -34_500 },
        ])
    );

    Ok(())
}

#[laravel::test]
async fn the_review_data_lists_only_the_accounts_the_forecast_includes(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let stranger = eur_user().await?;
    account_of(&stranger, AccountType::Checking, None, "EUR").await?;

    let review = review_data(&world.user, None).await?;

    let mut expected = vec![world.checking.id.to_string(), world.savings.id.to_string()];
    expected.sort();
    assert_eq!(ids_of(&review["accounts"]), expected);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// step 1: how next month is estimated
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn step_1_lists_each_income_category_then_each_expense_with_next_months_estimate_and_its_basis(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;

    let review = review_data(&world.user, None).await?;
    let estimates = &review["estimates"];

    assert_eq!(estimates["month"], "2026-12");
    assert_eq!(estimates["currencyCode"], "EUR");
    assert_eq!(estimates["unusableBudgets"], json!([]));
    assert_eq!(review_rows(&review, "income"), [row(Some("Salary"), 250_000, "median")]);
    assert_eq!(
        review_rows(&review, "expenses"),
        [
            row(Some("Housing"), 85_000, "median"),
            row(Some("Leisure"), 6000, "median")
        ]
    );
    let income = &estimates["income"][0];
    assert_eq!(income["accountId"], world.checking.id.to_string());
    assert_eq!(income["accountName"], "Checking");
    assert_eq!(income["currencyCode"], "EUR");
    assert_eq!(income["categoryId"], world.salary.id.to_string());
    assert_eq!(income["kind"], "income");

    Ok(())
}

#[laravel::test]
async fn step_1_puts_other_income_and_other_spending_last(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    monthly_described(
        &world.checking,
        "2026-08-20",
        3,
        -150_000,
        |index| format!("CASH {index}"),
        None,
    )
    .await?;
    monthly_described(
        &world.checking,
        "2026-08-21",
        3,
        40_000,
        |index| format!("BIZUM {index}"),
        None,
    )
    .await?;

    let review = review_data(&world.user, None).await?;

    assert_eq!(
        review_rows(&review, "expenses"),
        [
            row(Some("Housing"), 85_000, "median"),
            row(Some("Leisure"), 6000, "median"),
            row(None, 150_000, "median"),
        ]
    );
    assert_eq!(
        review_rows(&review, "income"),
        [row(Some("Salary"), 250_000, "median"), row(None, 40_000, "median")]
    );
    assert_eq!(
        review["estimates"]["expenses"]
            .as_array()
            .expect("expenses")
            .last()
            .expect("a last row")["categoryId"],
        Value::Null
    );

    Ok(())
}

#[laravel::test]
async fn step_1_lists_the_usual_transfers_apart_and_leaves_them_out_of_the_totals(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;

    let estimates = review_data(&world.user, None).await?["estimates"].clone();

    let transfers = estimates["transfers"].as_array().expect("transfers");
    assert_eq!(transfers.len(), 1);
    assert_eq!(transfers[0]["fromAccountName"], "Checking");
    assert_eq!(transfers[0]["toAccountName"], "Savings");
    assert_eq!(transfers[0]["amount"], 50_000);
    assert_eq!(transfers[0]["currencyCode"], "EUR");
    assert_eq!(
        estimates["totals"],
        json!({ "income": 250_000, "expenses": 91_000, "net": 159_000 })
    );

    Ok(())
}

#[laravel::test]
async fn step_1_narrows_to_the_account_reviewed(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;

    let estimates = review_data(&world.user, Some(world.savings.id)).await?["estimates"].clone();

    assert_eq!(estimates["income"], json!([]));
    assert_eq!(estimates["expenses"], json!([]));
    assert_eq!(estimates["transfers"].as_array().expect("transfers").len(), 1);
    assert_eq!(estimates["totals"], json!({ "income": 0, "expenses": 0, "net": 0 }));

    Ok(())
}

#[laravel::test]
async fn step_1_reviews_every_included_account_when_the_one_asked_for_is_left_out(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let loan = account_of(&world.user, AccountType::Loan, None, "EUR").await?;

    assert_eq!(review_data(&world.user, Some(loan.id)).await?["accountId"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn step_1_adds_the_totals_up_in_the_users_currency(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    create!(ExchangeRate::factory() {
        base_currency: "eur",
        date: day("2026-11-26"),
        rates: json!({ "eur": 1.0, "usd": 2.0 }),
    })
    .await?;
    let dollars = account_of(&world.user, AccountType::Checking, Some("Dollars"), "USD").await?;
    let groceries = category_named(&world.user, CategoryType::Expense, "Groceries").await?;
    monthly(&dollars, "2026-08-10", 3, -20_000, "GROCER", Some(&groceries)).await?;

    let estimates = review_data(&world.user, None).await?["estimates"].clone();
    let groceries = estimates["expenses"]
        .as_array()
        .expect("expenses")
        .iter()
        .find(|row| row["name"] == "Groceries")
        .expect("the groceries row");

    assert_eq!(groceries["amount"], 20_000);
    assert_eq!(groceries["currencyCode"], "USD");
    assert_eq!(estimates["totals"]["expenses"], 91_000 + 10_000);
    assert_eq!(estimates["unconvertedCurrencies"], json!([]));

    Ok(())
}

#[laravel::test]
async fn step_1_leaves_a_currency_without_a_rate_out_of_the_totals_and_says_so(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let _http = client::fake().with("*", 404);
    let pesos = account_of(&world.user, AccountType::Checking, None, "MXN").await?;
    let groceries = category_named(&world.user, CategoryType::Expense, "Groceries").await?;
    monthly(&pesos, "2026-08-10", 3, -20_000, "GROCER", Some(&groceries)).await?;

    let estimates = review_data(&world.user, None).await?["estimates"].clone();

    assert_eq!(estimates["totals"]["expenses"], 91_000);
    assert_eq!(estimates["unconvertedCurrencies"], json!(["MXN"]));

    Ok(())
}

#[laravel::test]
async fn step_1_shows_a_user_without_pro_next_month_too(app: Application) -> laravel::Result<()> {
    let _world = world(&app).await?;
    let free = eur_user().await?;
    let account = account_of(&free, AccountType::Checking, None, "EUR").await?;
    let housing = category_named(&free, CategoryType::Expense, "Housing").await?;
    monthly(&account, "2026-08-01", 3, -85_000, "ALQUILER", Some(&housing)).await?;

    let review = review_data(&free, None).await?;

    assert_eq!(review["estimates"]["month"], "2026-12");
    assert_eq!(
        review_rows(&review, "expenses"),
        [row(Some("Housing"), 85_000, "median")]
    );

    Ok(())
}

#[laravel::test]
async fn step_1_sends_nothing_to_estimate_without_an_account(app: Application) -> laravel::Result<()> {
    let _world = world(&app).await?;
    let empty = eur_user().await?;

    let review = review_data(&empty, None).await?;

    assert_eq!(review["estimates"], Value::Null);
    assert_eq!(review["uncategorized"], Value::Null);
    assert_eq!(review["annual"], json!([]));
    assert_eq!(review["accounts"], json!([]));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// the uncategorized notice
// ---------------------------------------------------------------------------------------------

/// `beforeEach()`: a user whose account spent `categorized` with a category and `uncategorized`
/// without one in each of August, September and October.
struct Solo {
    user: User,
    account: Account,
}

async fn solo(app: &Application) -> laravel::Result<Solo> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let account = account_of(&user, AccountType::Checking, None, "EUR").await?;

    Ok(Solo { user, account })
}

async fn spend(solo: &Solo, categorized: i64, uncategorized: i64) -> laravel::Result<()> {
    let groceries = category_named(&solo.user, CategoryType::Expense, "Groceries").await?;
    monthly(
        &solo.account,
        "2026-08-05",
        3,
        -categorized,
        "SUPERMARKET",
        Some(&groceries),
    )
    .await?;
    shops(&solo.account, "2026-08-06", -uncategorized).await
}

/// Three uncategorized charges, one a month, each with its own description.
async fn shops(account: &Account, first: &str, amount: i64) -> laravel::Result<()> {
    monthly_described(account, first, 3, amount, |index| format!("SHOP {index}"), None).await
}

#[laravel::test]
async fn the_uncategorized_notice_is_not_there_for_the_test_account_which_has_everything_categorized(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;

    assert_eq!(review_data(&world.user, None).await?["uncategorized"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_says_how_many_transactions_have_no_category_and_how_much_a_month_above_20_percent(
    app: Application,
) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 60_000, 30_000).await?;

    assert_eq!(
        review_data(&solo.user, None).await?["uncategorized"],
        json!({
            "count": 3,
            "monthlyAmount": 30_000,
            "currencyCode": "EUR",
            "from": "2026-08-01",
            "to": "2026-10-31",
            "accountIds": [solo.account.id],
        })
    );

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_is_not_there_at_exactly_20_percent(app: Application) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 80_000, 20_000).await?;

    assert_eq!(review_data(&solo.user, None).await?["uncategorized"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_is_there_just_above_20_percent(app: Application) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 80_000, 20_001).await?;

    assert_ne!(review_data(&solo.user, None).await?["uncategorized"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_counts_money_in_as_well_as_money_out(app: Application) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 80_000, 0).await?;
    monthly_described(
        &solo.account,
        "2026-08-28",
        3,
        30_000,
        |index| format!("BIZUM {index}"),
        None,
    )
    .await?;

    assert_eq!(
        review_data(&solo.user, None).await?["uncategorized"]["monthlyAmount"],
        30_000
    );

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_leaves_transfers_between_the_users_own_accounts_out(
    app: Application,
) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 80_000, 10_000).await?;
    let savings = account_of(&solo.user, AccountType::Savings, None, "EUR").await?;
    monthly(&solo.account, "2026-08-10", 3, -500_000, "TRASPASO", None).await?;
    monthly(&savings, "2026-08-10", 3, 500_000, "TRASPASO", None).await?;

    assert_eq!(review_data(&solo.user, None).await?["uncategorized"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_reads_only_the_last_three_complete_months(app: Application) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 80_000, 10_000).await?;
    charge(&solo.account, "2026-11-03", -900_000, "BIG SHOP THIS MONTH", None).await?;
    charge(&solo.account, "2026-07-03", -900_000, "BIG SHOP IN JULY", None).await?;

    assert_eq!(review_data(&solo.user, None).await?["uncategorized"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_reads_only_the_account_reviewed(app: Application) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    spend(&solo, 80_000, 0).await?;
    let other = account_of(&solo.user, AccountType::Checking, None, "EUR").await?;
    shops(&other, "2026-08-06", -50_000).await?;

    assert_eq!(
        review_data(&solo.user, Some(solo.account.id)).await?["uncategorized"],
        Value::Null
    );
    assert_eq!(
        review_data(&solo.user, Some(other.id)).await?["uncategorized"]["count"],
        3
    );
    assert_eq!(review_data(&solo.user, None).await?["uncategorized"]["count"], 3);

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_notice_converts_to_the_users_currency(app: Application) -> laravel::Result<()> {
    let solo = solo(&app).await?;
    create!(ExchangeRate::factory() {
        base_currency: "eur",
        date: day("2026-11-26"),
        rates: json!({ "eur": 1.0, "usd": 2.0 }),
    })
    .await?;
    spend(&solo, 80_000, 0).await?;
    let dollars = account_of(&solo.user, AccountType::Checking, None, "USD").await?;
    shops(&dollars, "2026-08-06", -60_000).await?;

    assert_eq!(
        review_data(&solo.user, None).await?["uncategorized"]["monthlyAmount"],
        30_000
    );

    Ok(())
}
