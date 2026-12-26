//! `/api/v1/budgets`: what the PHP suite (`tests/Feature/Api/V1/BudgetsTest.php`) can't check
//! against this app, and where Rust answers input PHP fails on.

use app::models::{Budget, BudgetPeriod, Category, PersonalAccessToken, User};
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::json;

use crate::support::QueryLog;

async fn writer(user: &User) -> laravel::Result<String> {
    let abilities = vec!["api:read".to_owned(), "api:write".to_owned()];
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities, None).await?;

    Ok(format!("Bearer {plain}"))
}

fn groceries(category: &Category) -> serde_json::Value {
    json!({
        "name": "Groceries",
        "allocated_amount": 50_000,
        "period_type": "monthly",
        "rollover_type": "reset",
        "category_ids": [category.id],
    })
}

/// An edit sending the values the budget already has writes nothing, as Eloquent's `update()` of
/// a clean model doesn't: `updated_at` stays.
#[laravel::test]
async fn an_edit_that_changes_nothing_leaves_the_budget_untouched(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let bearer = writer(&user).await?;
    app.post("/api/v1/budgets")
        .header("authorization", &bearer)
        .json(groceries(&category))
        .await
        .assert_status(201);
    let id = Budget::query()
        .filter(Budget::user_id.eq(user.id))
        .first()
        .await?
        .or_abort(500)?
        .id;
    db::table("budgets")
        .filter(db::col("id").eq(id))
        .update(db::values! { updated_at: "2026-01-01 00:00:00" })
        .await?;

    app.patch(format!("/api/v1/budgets/{id}"))
        .header("authorization", &bearer)
        .json(json!({ "name": "Groceries", "expense_type": "variable" }))
        .await
        .assert_ok()
        .assert_json_path("data.updated_at", json!("2026-01-01T00:00:00+00:00"));

    app.patch(format!("/api/v1/budgets/{id}"))
        .header("authorization", &bearer)
        .json(json!({ "name": "Food" }))
        .await
        .assert_ok()
        .assert_json_path("data.name", json!("Food"));
    let budget = Budget::find_or_fail(id).await?;
    assert_ne!(
        budget.updated_at.map(|at| at.to_string()),
        Some("2026-01-01T00:00:00Z".to_owned())
    );

    Ok(())
}

/// `distinct` there is case-sensitive, so a category sent twice in different case passes it. PHP
/// then links it twice and fails on the unique index (a `500`); here it is tracked once, its id
/// lowercased as PHP stores none.
#[laravel::test]
async fn a_category_sent_twice_in_different_case_is_tracked_once(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let mut body = groceries(&category);
    body["category_ids"] = json!([category.id.to_string(), category.id.to_string().to_uppercase()]);

    app.post("/api/v1/budgets")
        .header("authorization", &writer(&user).await?)
        .json(body)
        .await
        .assert_status(201)
        .assert_json_count_at("data.categories", 1)
        .assert_json_path("data.categories.0.id", json!(category.id));

    let linked: Vec<String> = db::table("budget_category").pluck::<String>("category_id").await?;
    assert_eq!(linked, vec![category.id.to_string()]);

    Ok(())
}

/// PHP casts `period_type` to a string to pick the start day's range, and fails (a `500`) on a
/// list; here it is refused as the invalid period it is.
#[laravel::test]
async fn a_period_type_sent_as_a_list_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let mut body = groceries(&category);
    body["period_type"] = json!(["monthly"]);

    app.post("/api/v1/budgets")
        .header("authorization", &writer(&user).await?)
        .json(body)
        .await
        .assert_status(422)
        .assert_json_path("errors.period_type.0", json!("The selected period type is invalid."));

    Ok(())
}

async fn october_budget(user: &User) -> laravel::Result<()> {
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let budget = create!(Budget::factory().monthly() { user_id: user.id }).await?;
    budget.categories().attach(category.id).await?;
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 1),
        end_date: date(2026, 10, 31),
        allocated_amount: 50_000,
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn a_page_of_budgets_takes_the_same_queries_however_many_it_holds(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let log = QueryLog::start();
    let queries_for = async |budgets: usize| {
        log.take();
        let response = app.get("/api/v1/budgets").header("authorization", &bearer).await;
        response.assert_ok();
        assert_eq!(response.json()["data"].as_array().map(Vec::len), Some(budgets));

        log.take()
    };

    october_budget(&user).await?;
    // The first request also resolves the token.
    queries_for(1).await;
    let one = queries_for(1).await;
    october_budget(&user).await?;
    october_budget(&user).await?;
    let three = queries_for(3).await;

    assert_eq!(three.len(), one.len(), "{three:#?}");

    Ok(())
}
