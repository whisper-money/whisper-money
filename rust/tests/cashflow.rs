//! The cashflow page and `CashflowAnalyticsController`, ported from the cases of
//! `tests/Feature/CashflowAggregateQueryTest.php` the PHP suite can't send to this app (they reach
//! the endpoints through a helper), plus the month buckets of `CashflowSummaryService::forMonths`.

use app::enums::{AccountType, CashflowBlock, CategoryType};
use app::models::{Account, Budget, BudgetPeriod, Category, ExchangeRate, Transaction, User};
use app::services::period::Period;
use app::services::{cashflow_aggregate, cashflow_block};
use laravel::db;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

async fn eur_user() -> laravel::Result<User> {
    create!(User::factory() { currency_code: "EUR", timezone: "UTC" }).await
}

async fn account(user: &User, currency_code: &str, ownership_percentage: i8) -> laravel::Result<Account> {
    create!(Account::factory() {
        user_id: user.id,
        currency_code,
        r#type: AccountType::Checking,
        ownership_percentage,
    })
    .await
}

async fn category(user: &User, r#type: CategoryType) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type }).await
}

async fn row(
    account: &Account,
    category: Option<&Category>,
    amount: i64,
    currency_code: &str,
) -> laravel::Result<Transaction> {
    row_on(account, category, amount, currency_code, date(2026, 5, 10)).await
}

async fn row_on(
    account: &Account,
    category: Option<&Category>,
    amount: i64,
    currency_code: &str,
    day: Date,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        amount,
        currency_code,
        transaction_date: day,
    })
    .await
}

async fn rate(day: Date, rates: Value) -> laravel::Result<()> {
    create!(ExchangeRate {
        base_currency: "eur",
        date: day,
        rates
    })
    .await?;

    Ok(())
}

const MAY: &str = "from=2026-05-01&to=2026-05-31";

async fn json_of(app: &Application, user: &User, uri: &str) -> Value {
    let response = app.get(uri).acting_as(user).await;
    response.assert_ok().assert_header("cache-control", "no-store, private");
    response.json()
}

/// May's expense as the summary, the trend, the sankey and the breakdown report it (`expenseEverywhere`).
async fn expense_everywhere(app: &Application, user: &User) -> [Value; 4] {
    [
        json_of(app, user, &format!("/api/cashflow/summary?{MAY}")).await["current"]["expense"].clone(),
        json_of(app, user, "/api/cashflow/trend?months=1&to=2026-05-31").await["data"][0]["expense"].clone(),
        json_of(app, user, &format!("/api/cashflow/sankey?{MAY}")).await["total_expense"].clone(),
        json_of(app, user, &format!("/api/cashflow/breakdown?{MAY}&type=expense")).await["total"].clone(),
    ]
}

#[laravel::test]
async fn a_partly_owned_account_rounds_its_share_per_row_on_every_surface(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = eur_user().await?;
    let shared = account(&user, "EUR", 50).await?;
    let groceries = category(&user, CategoryType::Expense).await?;
    row(&shared, Some(&groceries), -101, "EUR").await?;
    row(&shared, Some(&groceries), -101, "EUR").await?;
    row(&shared, None, -101, "EUR").await?;

    assert_eq!(
        expense_everywhere(&app, &user).await,
        [json!(153), json!(153), json!(153), json!(153)]
    );

    Ok(())
}

#[laravel::test]
async fn foreign_rows_convert_on_their_own_date_and_from_their_own_currency(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    rate(date(2026, 5, 10), json!({ "usd": 3 })).await?;
    rate(date(2026, 5, 11), json!({ "usd": 2 })).await?;
    let user = eur_user().await?;
    let dollars = account(&user, "USD", 100).await?;
    let euros = account(&user, "EUR", 100).await?;
    let groceries = category(&user, CategoryType::Expense).await?;
    row(&dollars, Some(&groceries), -100, "USD").await?;
    row(&dollars, Some(&groceries), -100, "USD").await?;
    row_on(&dollars, Some(&groceries), -100, "USD", date(2026, 5, 11)).await?;
    // Booked in dollars on a euro account, in the user's currency written in lower case, and with
    // no code of its own.
    row(&euros, Some(&groceries), -999, "USD").await?;
    row(&euros, Some(&groceries), -1_000, "eur").await?;
    row(&euros, Some(&groceries), -1_000, "").await?;

    let expected = json!(33 + 33 + 50 + 333 + 2_000);
    assert_eq!(
        expense_everywhere(&app, &user).await,
        [expected.clone(), expected.clone(), expected.clone(), expected]
    );

    Ok(())
}

#[laravel::test]
async fn deleted_accounts_count_at_face_value_and_deleted_categories_and_split_originals_not_at_all(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let user = eur_user().await?;
    let mut gone_account = account(&user, "USD", 40).await?;
    let euros = account(&user, "EUR", 100).await?;
    let groceries = category(&user, CategoryType::Expense).await?;
    let mut gone = category(&user, CategoryType::Expense).await?;
    row(&gone_account, Some(&groceries), -1_000, "").await?;
    row(&euros, Some(&gone), -700, "EUR").await?;
    let mut original = row(&euros, Some(&groceries), -1_000, "EUR").await?;
    for amount in [-600, -400] {
        let mut part = row(&euros, Some(&groceries), amount, "EUR").await?;
        update!(part {
            split_parent_id: Some(original.id)
        })
        .await?;
    }
    let now = laravel::now().timestamp();
    update!(gone_account { deleted_at: Some(now) }).await?;
    update!(gone { deleted_at: Some(now) }).await?;
    update!(original { deleted_at: Some(now) }).await?;

    assert_eq!(
        expense_everywhere(&app, &user).await,
        [json!(2_000), json!(2_000), json!(2_000), json!(2_000)]
    );

    Ok(())
}

#[laravel::test]
async fn transfers_stay_out_of_every_surface(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = eur_user().await?;
    let euros = account(&user, "EUR", 100).await?;
    let transfer = category(&user, CategoryType::Transfer).await?;
    row(&euros, Some(&transfer), -9_000, "EUR").await?;
    row(&euros, Some(&transfer), 9_000, "EUR").await?;
    row(
        &euros,
        Some(&category(&user, CategoryType::Expense).await?),
        -100,
        "EUR",
    )
    .await?;

    assert_eq!(
        expense_everywhere(&app, &user).await,
        [json!(100), json!(100), json!(100), json!(100)]
    );

    Ok(())
}

#[laravel::test]
async fn the_monthly_summary_puts_each_row_in_its_own_month(_app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = eur_user().await?;
    let shared = account(&user, "EUR", 50).await?;
    let groceries = category(&user, CategoryType::Expense).await?;
    let salary = category(&user, CategoryType::Income).await?;
    row_on(&shared, Some(&groceries), -101, "EUR", date(2026, 4, 30)).await?;
    row_on(&shared, Some(&groceries), -101, "EUR", date(2026, 5, 1)).await?;
    row_on(&shared, Some(&salary), 10_001, "EUR", date(2026, 5, 31)).await?;

    let months = cashflow_aggregate::for_months(user.id, None, "EUR", date(2026, 3, 15), date(2026, 5, 15)).await?;
    let figures: Vec<(String, Value, Value, Value)> = months
        .into_iter()
        .map(|(month, summary)| {
            (
                month,
                summary["income"].clone(),
                summary["expense"].clone(),
                summary["net"].clone(),
            )
        })
        .collect();

    assert_eq!(
        figures,
        vec![
            ("2026-03".to_owned(), json!(0), json!(0), json!(0)),
            ("2026-04".to_owned(), json!(0), json!(51), json!(-51)),
            ("2026-05".to_owned(), json!(5_001), json!(51), json!(4_950)),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_refund_crosses_the_sankey_and_stays_a_negative_row_in_the_breakdown(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let user = eur_user().await?;
    let euros = account(&user, "EUR", 100).await?;
    let mut shops = category(&user, CategoryType::Expense).await?;
    update!(shops { name: "Shops" }).await?;
    row(&euros, Some(&shops), 2_000, "EUR").await?;
    row(&euros, Some(&shops), -500, "EUR").await?;
    row(&euros, None, -300, "EUR").await?;

    let sankey = json_of(&app, &user, &format!("/api/cashflow/sankey?{MAY}")).await;
    assert_eq!(
        sankey["income_categories"][0]["category"]["name"],
        json!("Shops (refund)")
    );
    assert_eq!(sankey["income_categories"][0]["amount"], json!(1_500));
    assert_eq!(
        sankey["expense_categories"][0]["category"]["name"],
        json!("Unknown Expense")
    );
    assert_eq!(sankey["total_expense"], json!(300));

    let breakdown = json_of(&app, &user, &format!("/api/cashflow/breakdown?{MAY}&type=expense")).await;
    let rows: Vec<(Value, Value, Value)> = breakdown["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            (
                row["category_id"].clone(),
                row["amount"].clone(),
                row["percentage"].clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (Value::Null, json!(300), json!(0)),
            (json!(shops.id), json!(-1_500), json!(0))
        ]
    );
    assert_eq!(breakdown["total"], json!(-1_200));
    assert_eq!(
        breakdown["previous_period"],
        json!({ "from": "2026-04-01", "to": "2026-04-30" })
    );

    Ok(())
}

#[laravel::test]
async fn the_endpoints_validate_their_query(app: Application) -> laravel::Result<()> {
    let user = eur_user().await?;
    for (uri, field) in [
        ("/api/cashflow/summary?from=2026-05-01".to_owned(), "to"),
        (format!("/api/cashflow/sankey?{MAY}&parent=nope"), "parent"),
        ("/api/cashflow/trend?months=25".to_owned(), "months"),
        (format!("/api/cashflow/breakdown?{MAY}&type=savings"), "type"),
        (
            format!("/api/cashflow/breakdown?{MAY}&type=income&compare=yes"),
            "compare",
        ),
        (format!("/api/cashflow/category?{MAY}&category_id=nope"), "category_id"),
        ("/api/cashflow/monthly-savings?month=2026-13".to_owned(), "month"),
    ] {
        app.get(uri)
            .header("Accept", "application/json")
            .acting_as(&user)
            .await
            .assert_unprocessable()
            .assert_invalid(&[field]);
    }

    Ok(())
}

#[laravel::test]
async fn the_trend_ends_on_the_last_representable_month(app: Application) -> laravel::Result<()> {
    let user = eur_user().await?;

    let trend = json_of(&app, &user, "/api/cashflow/trend?from=0001-01-01&to=9999-12-31").await;

    assert_eq!(trend["data"].as_array().map(Vec::len), Some(24));
    assert_eq!(trend["data"][23]["month"], json!("9999-12"));

    Ok(())
}

/// PHP reads every page parameter with `is_string()`, so one sent as an array is dropped.
#[laravel::test]
async fn the_page_drops_parameters_sent_as_arrays(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.get("/cashflow?period[]=2026-01&period_type[]=year&category[]=x&compare[]=1")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("period", Value::Null)
        .equals("periodType", "month")
        .equals("compare", false);

    Ok(())
}

/// A row of MySQL's `EXPLAIN`.
#[derive(db::FromRow)]
struct PlanStep {
    select_type: String,
    table: Option<String>,
    possible_keys: Option<String>,
}

/// A handful of rows makes any plan a full scan, so this checks the index is on offer to the outer
/// query rather than which one MySQL picks.
#[laravel::test]
async fn a_block_lets_the_outer_transactions_be_read_by_index_instead_of_scanning_the_table(
    _app: Application,
) -> laravel::Result<()> {
    let user = eur_user().await?;
    let checking = account(&user, "EUR", 100).await?;
    let food = category(&user, CategoryType::Expense).await?;
    let rent = category(&user, CategoryType::Expense).await?;
    let budget = create!(Budget::factory().monthly() { user_id: user.id }).await?;
    budget.categories().attach(rent.id).await?;
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 1),
        end_date: date(2026, 10, 31),
    })
    .await?;
    for category in [&food, &rent] {
        row_on(&checking, Some(category), -4_000, "EUR", date(2026, 10, 10)).await?;
    }

    let october = Period::new(date(2026, 10, 1), date(2026, 10, 31));
    let block = cashflow_block::condition(CashflowBlock::General, user.id, october).await?;
    let sql = Transaction::query().filter(block).to_sql()?;
    let mut explain = db::default_connection()?.query(db::AssertSqlSafe(format!("explain {}", sql.text())));
    for binding in sql.bindings() {
        explain = explain.bind(binding.clone());
    }
    let plan: Vec<PlanStep> = explain.select_as().await?;

    let outer = plan.iter().find(|step| step.select_type == "PRIMARY");
    let outer = outer.expect("the outer query");
    assert_eq!(outer.table.as_deref(), Some("transactions"));
    let keys = outer.possible_keys.as_deref().unwrap_or_default();
    assert!(
        keys.split(',').any(|key| key == "idx_transactions_budget_lookup"),
        "{keys}"
    );

    Ok(())
}
