//! `App\Services\CashflowAggregateQuery`, `CashflowSummaryService::forComparedPeriods` and
//! `CategorySpendingService`, ported from `tests/Feature/CashflowSummaryServiceTest.php`,
//! `CategorySpendingServiceTest.php` and the summary side of `CashflowAggregateQueryTest.php`.

use app::enums::{AccountType, CategoryType};
use app::models::{Account, Category, ExchangeRate, Label, Transaction, User};
use app::services::period::Period;
use app::services::{cashflow_aggregate, cashflow_analytics, category_spending};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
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

async fn movement(
    account: &Account,
    category: Option<&Category>,
    amount: i64,
    day: Date,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        amount,
        currency_code: account.currency_code.clone(),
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

fn november() -> Period {
    Period::new(date(2026, 11, 1), date(2026, 11, 30))
}

async fn summary_of(user: &User, period: Period) -> laravel::Result<Value> {
    Ok(cashflow_aggregate::summary(user.id, &user.currency_code, period, period.previous()).await?["current"].clone())
}

fn amounts_by_category(rows: &[Value]) -> Vec<(String, i64)> {
    rows.iter()
        .map(|row| {
            (
                row["category_id"].as_str().unwrap_or_default().to_owned(),
                row["amount"].as_i64().unwrap_or_default(),
            )
        })
        .collect()
}

#[laravel::test]
async fn it_derives_net_and_savings_rate_from_income_and_expense(_app: Application) -> laravel::Result<()> {
    let user = eur_user().await?;
    let account = account(&user, "EUR", 100).await?;
    movement(
        &account,
        Some(&category(&user, CategoryType::Income).await?),
        100_000,
        date(2026, 11, 10),
    )
    .await?;
    movement(
        &account,
        Some(&category(&user, CategoryType::Expense).await?),
        -40_000,
        date(2026, 11, 10),
    )
    .await?;

    let summary = summary_of(&user, november()).await?;

    assert_eq!(summary["income"], json!(100_000));
    assert_eq!(summary["expense"], json!(40_000));
    assert_eq!(summary["net"], json!(60_000));
    assert_eq!(summary["savings_rate"], json!(60));

    Ok(())
}

#[laravel::test]
async fn it_avoids_division_by_zero_and_reports_a_negative_net(_app: Application) -> laravel::Result<()> {
    let user = eur_user().await?;
    assert_eq!(summary_of(&user, november()).await?["savings_rate"], json!(0));

    let account = account(&user, "EUR", 100).await?;
    movement(
        &account,
        Some(&category(&user, CategoryType::Expense).await?),
        -10_000,
        date(2026, 11, 10),
    )
    .await?;
    let summary = summary_of(&user, november()).await?;

    assert_eq!(summary["net"], json!(-10_000));
    assert_eq!(summary["savings_rate"], json!(0));

    Ok(())
}

#[laravel::test]
async fn it_caps_the_savings_rate_at_everything_that_came_in(_app: Application) -> laravel::Result<()> {
    let user = eur_user().await?;
    let account = account(&user, "EUR", 100).await?;
    let income = category(&user, CategoryType::Income).await?;
    let expense = category(&user, CategoryType::Expense).await?;
    movement(&account, Some(&income), 341_800, date(2026, 11, 10)).await?;
    movement(&account, Some(&expense), 1_326_400, date(2026, 11, 10)).await?;

    let summary = summary_of(&user, november()).await?;

    assert_eq!(summary["savings_rate"], json!(100));
    assert_eq!(summary["expense"], json!(-1_326_400));
    assert_eq!(summary["net"], json!(1_668_200));

    Ok(())
}

#[laravel::test]
async fn it_rounds_the_savings_rate_and_keeps_overspending_negative(_app: Application) -> laravel::Result<()> {
    let user = eur_user().await?;
    let account = account(&user, "EUR", 100).await?;
    let income = category(&user, CategoryType::Income).await?;
    let expense = category(&user, CategoryType::Expense).await?;
    movement(&account, Some(&income), 100_000, date(2026, 11, 10)).await?;
    movement(&account, Some(&expense), -33_333, date(2026, 11, 10)).await?;
    assert_eq!(summary_of(&user, november()).await?["savings_rate"], json!(66.7));

    movement(&account, Some(&expense), -266_667, date(2026, 11, 10)).await?;
    assert_eq!(summary_of(&user, november()).await?["savings_rate"], json!(-200));

    Ok(())
}

#[laravel::test]
async fn it_counts_foreign_and_uncategorized_rows_in_the_users_currency(_app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    rate(date(2026, 11, 10), json!({ "usd": 1.25 })).await?;
    let user = eur_user().await?;
    let dollars = account(&user, "USD", 100).await?;
    let euros = account(&user, "EUR", 100).await?;
    movement(
        &dollars,
        Some(&category(&user, CategoryType::Expense).await?),
        -10_000,
        date(2026, 11, 10),
    )
    .await?;
    movement(&euros, None, -2_100, date(2026, 11, 10)).await?;

    assert_eq!(summary_of(&user, november()).await?["expense"], json!(10_100));

    Ok(())
}

#[laravel::test]
async fn it_rounds_each_row_converted_or_shared_on_its_own(_app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    rate(date(2026, 5, 10), json!({ "usd": 3 })).await?;
    rate(date(2026, 5, 11), json!({ "usd": 2 })).await?;
    let user = eur_user().await?;
    let groceries = category(&user, CategoryType::Expense).await?;
    let shared = account(&user, "EUR", 50).await?;
    let dollars = account(&user, "USD", 100).await?;
    for _ in 0..2 {
        movement(&shared, Some(&groceries), -101, date(2026, 5, 10)).await?;
        movement(&dollars, Some(&groceries), -100, date(2026, 5, 10)).await?;
    }
    movement(&shared, None, -101, date(2026, 5, 10)).await?;
    movement(&dollars, Some(&groceries), -100, date(2026, 5, 11)).await?;

    let may = Period::new(date(2026, 5, 1), date(2026, 5, 31));

    assert_eq!(summary_of(&user, may).await?["expense"], json!(153 + 116));

    Ok(())
}

#[laravel::test]
async fn deleted_accounts_count_at_face_value_and_deleted_categories_on_neither_side(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let user = eur_user().await?;
    let mut gone_account = account(&user, "USD", 40).await?;
    let mut gone = category(&user, CategoryType::Expense).await?;
    let groceries = category(&user, CategoryType::Expense).await?;
    let mut row = movement(&gone_account, Some(&groceries), -1_000, date(2026, 11, 10)).await?;
    update!(row { currency_code: "" }).await?;
    movement(
        &account(&user, "EUR", 100).await?,
        Some(&gone),
        -700,
        date(2026, 11, 10),
    )
    .await?;
    let now = laravel::now().timestamp();
    update!(gone_account { deleted_at: Some(now) }).await?;
    update!(gone { deleted_at: Some(now) }).await?;

    assert_eq!(summary_of(&user, november()).await?["expense"], json!(1_000));

    Ok(())
}

#[laravel::test]
async fn it_adds_the_categories_and_the_uncategorized_spending_up_to_the_cashflow_expense(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let _http = client::fake();
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let food = category(&user, CategoryType::Expense).await?;
    let home = category(&user, CategoryType::Expense).await?;
    let salary = category(&user, CategoryType::Income).await?;
    let transfer = category(&user, CategoryType::Transfer).await?;
    let dollars = account(&user, "USD", 100).await?;
    let shared = account(&user, "EUR", 50).await?;
    let archived = create!(Account::factory() {
        user_id: user.id,
        currency_code: "EUR",
        archived_at: Some("2026-11-05T10:00:00Z".parse::<Timestamp>()?),
    })
    .await?;
    rate(date(2026, 11, 10), json!({ "usd": 2.0 })).await?;
    let day = date(2026, 11, 10);

    movement(&main, Some(&food), -30_000, day).await?;
    movement(&main, Some(&food), 5_000, day).await?;
    movement(&dollars, Some(&home), -20_000, day).await?;
    movement(&shared, Some(&home), -8_000, day).await?;
    movement(&main, None, -4_000, day).await?;
    movement(&main, None, -1_000, day).await?;
    movement(&main, None, 9_000, day).await?;
    movement(&main, Some(&salary), 200_000, day).await?;
    movement(&main, Some(&transfer), -50_000, day).await?;
    movement(&archived, Some(&food), -7_000, date(2026, 11, 6)).await?;
    movement(&archived, None, -7_000, date(2026, 11, 6)).await?;

    let spending = category_spending::compared_expense(&user, november(), None).await?;

    assert_eq!(
        amounts_by_category(&spending.categories),
        [(food.id.to_string(), 25_000), (home.id.to_string(), 14_000)]
    );
    assert_eq!(spending.uncategorized, 5_000);
    assert_eq!(spending.total, 44_000);
    assert_eq!(summary_of(&user, november()).await?["expense"], json!(44_000));
    assert!(spending.categories.iter().all(|row| row["total_amount"] == 44_000));

    Ok(())
}

#[laravel::test]
async fn it_leaves_out_onboarding_estimates(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let rent = category(&user, CategoryType::Expense).await?;
    let estimate = create!(Label::factory().estimate() { user_id: user.id }).await?;
    let day = date(2026, 11, 10);
    movement(&main, Some(&rent), -90_000, day)
        .await?
        .attach_labels([estimate.id])
        .await?;
    movement(&main, None, -5_000, day)
        .await?
        .attach_labels([estimate.id])
        .await?;
    movement(&main, Some(&rent), -1_000, day).await?;

    let spending = category_spending::compared_expense(&user, november(), None).await?;

    assert_eq!(
        amounts_by_category(&spending.categories),
        [(rent.id.to_string(), 1_000)]
    );
    assert_eq!((spending.uncategorized, spending.total), (0, 1_000));
    assert_eq!(
        category_spending::uncategorized_expense_count(&user, november()).await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn it_compares_each_category_with_the_month_before(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let food = category(&user, CategoryType::Expense).await?;
    let travel = category(&user, CategoryType::Expense).await?;
    movement(&main, Some(&food), -3_000, date(2026, 11, 10)).await?;
    movement(&main, Some(&food), -2_000, date(2026, 10, 31)).await?;
    movement(&main, Some(&food), -9_999, date(2026, 9, 30)).await?;
    movement(&main, Some(&travel), -1_000, date(2026, 11, 10)).await?;

    let spending = category_spending::compared_expense(&user, november(), None).await?;
    let previous = |id: Uuid| {
        spending
            .categories
            .iter()
            .find(|row| row["category_id"] == json!(id))
            .map(|row| row["previous_amount"].clone())
    };

    assert_eq!(previous(food.id), Some(json!(2_000)));
    assert_eq!(previous(travel.id), Some(json!(0)));

    Ok(())
}

#[laravel::test]
async fn it_ranks_the_ten_root_categories_that_took_the_most(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let parent = category(&user, CategoryType::Expense).await?;
    let child = create!(Category::factory().child_of(&parent) { user_id: user.id }).await?;
    let refunded = category(&user, CategoryType::Expense).await?;
    let day = date(2026, 11, 10);
    movement(&main, Some(&parent), -500, day).await?;
    movement(&main, Some(&child), -10_000, day).await?;
    movement(&main, Some(&refunded), 2_000, day).await?;
    for amount in 1..=10 {
        movement(
            &main,
            Some(&category(&user, CategoryType::Expense).await?),
            -amount * 100,
            day,
        )
        .await?;
    }

    let spending = category_spending::compared_expense(&user, november(), None).await?;

    assert_eq!(spending.categories.len(), 10);
    assert_eq!(spending.categories[0]["category_id"], json!(parent.id));
    assert_eq!(spending.categories[0]["amount"], json!(10_500));
    assert_eq!(spending.categories[9]["amount"], json!(200));
    assert_eq!(spending.total, 10_500 + 5_500 - 2_000);

    Ok(())
}

#[laravel::test]
async fn it_drills_into_a_parent_without_the_uncategorized_spending(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let food = category(&user, CategoryType::Expense).await?;
    let groceries = create!(Category::factory().child_of(&food) { user_id: user.id }).await?;
    let day = date(2026, 11, 10);
    movement(&main, Some(&food), -1_000, day).await?;
    movement(&main, Some(&groceries), -3_000, day).await?;
    movement(&main, None, -5_000, day).await?;

    let spending = category_spending::compared_expense(&user, november(), Some(food.id)).await?;
    let amounts: Vec<Value> = spending.categories.iter().map(|row| row["amount"].clone()).collect();

    assert_eq!(amounts, [json!(3_000), json!(1_000)]);
    assert_eq!((spending.uncategorized, spending.total), (0, 4_000));

    Ok(())
}

#[laravel::test]
async fn it_tells_whether_the_period_holds_onboarding_estimates(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let estimate = create!(Label::factory().estimate() { user_id: user.id }).await?;
    movement(&main, None, -1_000, date(2026, 10, 31))
        .await?
        .attach_labels([estimate.id])
        .await?;
    movement(&main, None, -1_000, date(2026, 11, 10)).await?;

    assert!(!category_spending::has_estimates(&user, november()).await?);

    movement(&main, None, -1_000, date(2026, 11, 10))
        .await?
        .attach_labels([estimate.id])
        .await?;

    assert!(category_spending::has_estimates(&user, november()).await?);

    Ok(())
}

#[laravel::test]
async fn it_counts_the_uncategorized_outflows_of_the_period_by_the_cashflow_rules(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-15T12:00:00Z".parse::<Timestamp>()?);
    let user = eur_user().await?;
    let main = account(&user, "EUR", 100).await?;
    let archived = create!(Account::factory() {
        user_id: user.id,
        currency_code: "EUR",
        archived_at: Some("2026-11-05T10:00:00Z".parse::<Timestamp>()?),
    })
    .await?;
    movement(&main, None, -1_000, date(2026, 11, 10)).await?;
    movement(&main, None, -2_000, date(2026, 11, 30)).await?;
    movement(&main, None, 3_000, date(2026, 11, 10)).await?;
    movement(&main, None, -4_000, date(2026, 10, 31)).await?;
    movement(
        &main,
        Some(&category(&user, CategoryType::Expense).await?),
        -5_000,
        date(2026, 11, 10),
    )
    .await?;
    movement(&archived, None, -6_000, date(2026, 11, 6)).await?;
    let stranger = User::factory().create().await?;
    create!(Transaction::factory() {
        user_id: stranger.id,
        account_id: main.id,
        category_id: None::<Uuid>,
        amount: -7_000_i64,
        transaction_date: date(2026, 11, 10),
    })
    .await?;

    assert_eq!(
        category_spending::uncategorized_expense_count(&user, november()).await?,
        2
    );

    Ok(())
}

/// EUR 10.00 + USD 20.00 at 1.10, 40 % of USD 50.00 and an onboarding estimate, in one category.
#[laravel::test]
async fn the_spending_by_category_and_its_total_match_the_cashflow_across_currencies(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let day = date(2026, 11, 10);
    rate(day, json!({ "usd": 1.1 })).await?;
    let user = eur_user().await?;
    let euros = account(&user, "EUR", 100).await?;
    let dollars = account(&user, "USD", 100).await?;
    let shared_dollars = account(&user, "USD", 40).await?;
    let food = category(&user, CategoryType::Expense).await?;
    let estimate = create!(Label::factory().estimate() { user_id: user.id }).await?;
    let spent = async || -> laravel::Result<i64> {
        let nodes = category_spending::for_period(&user, november(), None).await?;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].category_id, Some(food.id));

        let cashflow = cashflow_analytics::for_range(&user, november()).await?;
        let row = cashflow["sankey"]["expense_categories"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["category_id"] == json!(food.id)))
            .expect("the category in the cashflow");
        assert_eq!(row["amount"], json!(nodes[0].amount));
        assert_eq!(
            category_spending::expense_total(&user, november()).await?,
            nodes[0].amount
        );

        Ok(nodes[0].amount)
    };

    movement(&euros, Some(&food), -1_000, day).await?;
    movement(&dollars, Some(&food), -2_000, day).await?;
    movement(&euros, None, -700, day).await?;
    assert_eq!(spent().await?, 2_818);

    movement(&shared_dollars, Some(&food), -5_000, day).await?;
    assert_eq!(spent().await?, 2_818 + 1_818);

    movement(&euros, Some(&food), -300, day)
        .await?
        .attach_labels([estimate.id])
        .await?;
    assert_eq!(spent().await?, 2_818 + 1_818 + 300);

    Ok(())
}

#[laravel::test]
async fn the_expense_total_is_never_below_zero(_app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let day = date(2026, 11, 10);
    rate(day, json!({ "usd": 1.1 })).await?;
    let user = eur_user().await?;
    let food = category(&user, CategoryType::Expense).await?;
    movement(&account(&user, "EUR", 100).await?, Some(&food), -1_000, day).await?;
    movement(&account(&user, "USD", 100).await?, Some(&food), 2_000, day).await?;

    assert_eq!(category_spending::expense_total(&user, november()).await?, 0);

    Ok(())
}
