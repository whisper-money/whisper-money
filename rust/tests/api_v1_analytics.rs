//! `/api/v1/analytics/*`: what the PHP suite (`tests/Feature/Api/V1/AnalyticsTest.php`,
//! `DashboardFiguresTest.php`) can't check against this app.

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

/// A child's spending rolls up into its parent at the top level, and drilling into the parent
/// ranks the child and what sits on the parent itself. Another user's spending in the same
/// category tree never counts, nor does a refund that nets a category below zero.
#[laravel::test]
async fn spending_by_category_rolls_children_up_and_drills_into_a_parent(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let stranger = User::factory().create().await?;
    let food = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense, name: "Food" }).await?;
    let groceries = create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Expense,
        name: "Groceries",
        parent_id: Some(food.id),
    })
    .await?;
    let refunded = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let theirs = create!(Account::factory() { user_id: stranger.id }).await?;
    for (account, category, amount) in [
        (&account, &groceries, -3_000),
        (&account, &food, -1_000),
        (&account, &refunded, 500),
        (&theirs, &groceries, -9_000),
    ] {
        create!(Transaction::factory() {
            user_id: account.user_id,
            account_id: account.id,
            category_id: Some(category.id),
            amount: amount,
            transaction_date: date(2026, 10, 10),
        })
        .await?;
    }
    let bearer = reader(&user).await?;
    let october = "/api/v1/analytics/spending-by-category?from=2026-10-01&to=2026-10-31";

    app.get(october)
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_path("data.total", json!(4_000))
        .assert_json_path("data.categories.0.category_id", json!(food.id))
        .assert_json_path("data.categories.0.amount", json!(4_000))
        .assert_json_path("data.categories.0.has_children", json!(true))
        .assert_json_count_at("data.categories", 1);
    app.get(format!("{october}&parent_category_id={}", food.id))
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_path("data.total", json!(4_000))
        .assert_json_path("data.categories.0.category_id", json!(groceries.id))
        .assert_json_path("data.categories.1.is_direct", json!(true))
        .assert_json_path("data.categories.1.amount", json!(1_000));

    Ok(())
}

/// The cashflow's trend has a row per month, so its range stops at 24 months where the others
/// stop at 120; a reversed range answers under `to` alone.
#[laravel::test]
async fn each_endpoint_caps_the_months_a_range_touches(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = reader(&user).await?;

    app.get("/api/v1/analytics/cashflow?from=2024-10-01&to=2026-10-31")
        .header("authorization", &bearer)
        .await
        .assert_status(422)
        .assert_json_path("errors.to.0", json!("The range can touch at most 24 calendar months."));
    app.get("/api/v1/analytics/spending-by-label?from=2024-10-01&to=2026-10-31")
        .header("authorization", &bearer)
        .await
        .assert_ok();
    app.get("/api/v1/analytics/spending-by-label?from=2016-10-01&to=2026-10-31")
        .header("authorization", &bearer)
        .await
        .assert_status(422)
        .assert_json_path("errors.to.0", json!("The range can touch at most 120 calendar months."));
    app.get("/api/v1/analytics/spending-by-label?from=2026-10-31&to=2026-10-01")
        .header("authorization", &bearer)
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.to.0",
            json!("The to field must be a date after or equal to from."),
        )
        .assert_json_missing_path("errors.from");

    Ok(())
}
