//! `GET /api/v1/analytics/aggregate`: what `tests/Feature/Api/V1/AggregateTest.php` can't check
//! against this app.

use app::enums::CategoryType;
use app::models::{Account, Category, PersonalAccessToken, Transaction, User};
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::json;

async fn reader(user: &User) -> laravel::Result<String> {
    let (_, plain) = PersonalAccessToken::issue(user, "api", vec!["api:read".to_owned()], None).await?;

    Ok(format!("Bearer {plain}"))
}

/// Comma-separated lists read as arrays; each category is a series with a bucket for every month
/// of the range, zeros where nothing was booked, sorted by name; and picking a parent category
/// takes its children in unless `include_subcategories=false`.
#[laravel::test]
async fn a_comma_list_groups_every_series_over_every_month(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let food = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense, name: "Food" }).await?;
    let groceries = create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Expense,
        name: "Groceries",
        parent_id: Some(food.id),
    })
    .await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    for (category, amount, day) in [
        (&food, -1_000, date(2026, 9, 3)),
        (&groceries, -2_500, date(2026, 11, 20)),
    ] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            amount: amount,
            transaction_date: day,
        })
        .await?;
    }
    let bearer = reader(&user).await?;
    let url = format!(
        "/api/v1/analytics/aggregate?from=2026-09-01&to=2026-11-30&group_by=category,month&metrics=sum&category_ids={}",
        food.id
    );

    app.get(&url)
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_count_at("data.buckets", 6)
        .assert_json_path("data.group_by", json!(["category", "month"]))
        .assert_json_path("data.buckets.0.month", json!("2026-09"))
        .assert_json_path("data.buckets.0.category_name", json!("Food"))
        .assert_json_path("data.buckets.0.sum", json!(-1_000))
        .assert_json_path("data.buckets.1.category_name", json!("Groceries"))
        .assert_json_path("data.buckets.1.sum", json!(0))
        .assert_json_path("data.buckets.5.sum", json!(-2_500));
    app.get(format!("{url}&include_subcategories=false"))
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_count_at("data.buckets", 3);

    Ok(())
}

/// A year of days for each of two series is past the 1000-bucket cap: refused under `group_by`
/// rather than cut short. The last day a date can be still ends the periods.
#[laravel::test]
async fn too_many_buckets_are_refused_and_the_last_day_ends_the_periods(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    for amount in [-1_000, 2_000] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            amount: amount,
            transaction_date: date(2026, 1, 10),
        })
        .await?;
    }
    let bearer = reader(&user).await?;

    app.get("/api/v1/analytics/aggregate?from=2025-01-01&to=2026-12-31&group_by=day,type")
        .header("authorization", &bearer)
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.group_by.0",
            json!("This aggregation returns more than 1000 buckets. Narrow the date range, group by a longer period or by fewer dimensions, or filter the transactions."),
        );

    app.get("/api/v1/analytics/aggregate?from=9999-12-30&to=9999-12-31&group_by=day")
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_count_at("data.buckets", 2)
        .assert_json_path("data.buckets.1.day", json!("9999-12-31"));

    Ok(())
}
