//! The analysis drawers: `TransactionAnalysisController` (the transactions page's, over its
//! filters) and `CategoryMonthlyBreakdownController` (a category's twelve months). The PHP suite
//! checks both end to end against this app (`TransactionAnalysisTest.php`,
//! `CategoryMonthlyBreakdownTest.php`); these pin the tree rollups and the currency rules.

use app::enums::CategoryType;
use app::models::{Account, Category, ExchangeRate, Transaction, User};
use laravel::http::client;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::json;

async fn usd_user() -> laravel::Result<User> {
    create!(User::factory() { currency_code: "USD" }).await
}

async fn category(user: &User, name: &str, parent: Option<&Category>) -> laravel::Result<Category> {
    create!(Category::factory() {
        user_id: user.id,
        name,
        r#type: CategoryType::Expense,
        parent_id: parent.map(|parent| parent.id),
    })
    .await
}

async fn spend(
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

#[laravel::test]
async fn a_drilled_analysis_nests_grandchildren_and_shows_the_parents_own_spend(
    app: Application,
) -> laravel::Result<()> {
    let user = usd_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let food = category(&user, "Food", None).await?;
    let dining = category(&user, "Dining", Some(&food)).await?;
    let coffee = category(&user, "Coffee", Some(&dining)).await?;
    let groceries = category(&user, "Groceries", Some(&food)).await?;
    let day = date(2026, 3, 10);
    spend(&account, Some(&coffee), -1_000, "USD", day).await?;
    spend(&account, Some(&dining), -3_000, "USD", day).await?;
    spend(&account, Some(&groceries), -5_000, "USD", day).await?;
    spend(&account, Some(&food), -500, "USD", day).await?;

    let response = app
        .get(format!("/api/transactions/analysis?category_ids[]={}", food.id))
        .acting_as(&user)
        .await;
    response.assert_ok().assert_header("cache-control", "no-store, private");
    let body = response.json();

    let rows: Vec<_> = body["by_category"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| (row["name"].clone(), row["amount"].clone(), row["children"].clone()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (json!("Groceries"), json!(5_000), json!([])),
            (
                json!("Dining"),
                json!(4_000),
                json!([
                    { "category_id": dining.id, "name": "Direct", "color": dining.color, "icon": dining.icon, "amount": 3_000 },
                    { "category_id": coffee.id, "name": "Coffee", "color": coffee.color, "icon": coffee.icon, "amount": 1_000 },
                ])
            ),
            (json!("Direct"), json!(500), json!([])),
        ]
    );
    assert_eq!(body["summary"]["expense"], json!(9_500));
    assert_eq!(body["over_time"]["points"][0]["label"], json!("Mar 10"));

    Ok(())
}

#[laravel::test]
async fn the_analysis_converts_foreign_rows_at_the_owners_share(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = usd_user().await?;
    let shared =
        create!(Account::factory() { user_id: user.id, currency_code: "EUR", ownership_percentage: 50i8 }).await?;
    let day = date(2026, 3, 10);
    create!(ExchangeRate {
        base_currency: "usd",
        date: day,
        rates: json!({ "eur": 0.5 })
    })
    .await?;
    spend(&shared, None, -1_001, "", day).await?;
    spend(&shared, None, -2_000, "EUR", date(2026, 6, 1)).await?;

    let response = app.get("/api/transactions/analysis").acting_as(&user).await;
    response.assert_ok();
    let body = response.json();

    // 1,001 EUR cents at 0.5 is 2,002 USD cents, half of it the owner's; the June row has no rate
    // and keeps its amount.
    assert_eq!(body["largest_expenses"][0]["amount"], json!(1_001));
    assert_eq!(body["largest_expenses"][1]["amount"], json!(1_000));
    assert_eq!(body["summary"]["expense"], json!(2_001));
    assert_eq!(body["over_time"]["bucket"], json!("month"));
    assert_eq!(body["over_time"]["points"].as_array().map(Vec::len), Some(4));

    Ok(())
}

#[laravel::test]
async fn the_monthly_breakdown_stacks_the_richest_children_and_folds_the_rest(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-15T12:00:00Z".parse::<Timestamp>()?);
    let user = usd_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let archived = create!(Account::factory() {
        user_id: user.id,
        currency_code: "USD",
        archived_at: "2026-05-01T08:00:00Z".parse::<Timestamp>()?,
    })
    .await?;
    let root = category(&user, "Root", None).await?;
    let mut children: Vec<Category> = Vec::new();
    for (index, name) in ["A", "B", "C", "D", "E", "F", "G"].into_iter().enumerate() {
        let child = category(&user, name, Some(&root)).await?;
        spend(
            &account,
            Some(&child),
            -1_000 * (i64::try_from(index)? + 1),
            "USD",
            date(2026, 6, 1),
        )
        .await?;
        children.push(child);
    }
    let grandchild = category(&user, "Under A", Some(&children[0])).await?;
    spend(&account, Some(&grandchild), -10_000, "USD", date(2026, 5, 3)).await?;
    spend(&account, Some(&root), 200, "USD", date(2026, 6, 2)).await?;
    spend(&archived, Some(&children[1]), -99_000, "USD", date(2026, 5, 2)).await?;
    spend(&account, Some(&children[1]), -99_000, "USD", date(2025, 6, 30)).await?;

    let response = app
        .get(format!("/api/categories/{}/monthly-breakdown", root.id))
        .acting_as(&user)
        .await;
    response.assert_ok();
    let body = response.json();

    let keys: Vec<String> = body["series"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|series| series["key"].as_str().map(str::to_owned))
        .collect();
    let id = |category: &Category| category.id.to_string();
    assert_eq!(
        keys,
        [
            id(&children[0]),
            id(&children[6]),
            id(&children[5]),
            id(&children[4]),
            id(&children[3]),
            id(&children[2]),
            "other".to_owned(),
            "direct".to_owned(),
        ]
    );
    let june = &body["months"][11];
    assert_eq!(june["key"], json!("2026-06"));
    assert_eq!(june["other"], json!(2_000));
    assert_eq!(june["direct"], json!(-200));
    assert_eq!(body["months"][10][id(&children[0])], json!(10_000));
    assert_eq!(body["months"][0]["key"], json!("2025-07"));
    assert_eq!(body["summary"]["trend_percentage"], json!(null));

    Ok(())
}

#[laravel::test]
async fn another_users_category_is_forbidden(app: Application) -> laravel::Result<()> {
    let user = usd_user().await?;
    let theirs = create!(Category::factory() { user_id: usd_user().await?.id }).await?;

    app.get(format!("/api/categories/{}/monthly-breakdown", theirs.id))
        .acting_as(&user)
        .await
        .assert_forbidden();
    app.get(format!("/api/categories/{}/monthly-breakdown", Uuid::nil()))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn refunds_stay_signed_and_the_chart_switches_to_months_past_sixty_two_days(
    app: Application,
) -> laravel::Result<()> {
    let user = usd_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let shopping = category(&user, "Shopping", None).await?;
    let first = date(2026, 1, 1);
    spend(&account, Some(&shopping), -1_000, "USD", first).await?;
    spend(&account, Some(&shopping), 3_000, "USD", first).await?;
    spend(&account, None, -700, "USD", date(2026, 3, 4)).await?;

    let analysis = |query: String| {
        let app = &app;
        let user = &user;
        async move {
            let response = app
                .get(format!("/api/transactions/analysis{query}"))
                .acting_as(user)
                .await;
            response.assert_ok();
            response.json()
        }
    };

    // Day 0 to day 62: still a bucket a day.
    let body = analysis(String::new()).await;
    assert_eq!(body["over_time"]["bucket"], json!("day"));
    assert_eq!(body["over_time"]["points"].as_array().map(Vec::len), Some(63));
    let rows: Vec<_> = body["by_category"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| (row["name"].clone(), row["amount"].clone()))
        .collect();
    assert_eq!(
        rows,
        vec![(json!("Uncategorized"), json!(700)), (json!("Shopping"), json!(-2_000))]
    );
    assert_eq!(body["summary"]["expense"], json!(-1_300));

    spend(&account, None, -1, "USD", date(2026, 3, 5)).await?;
    let body = analysis(String::new()).await;
    assert_eq!(body["over_time"]["bucket"], json!("month"));
    assert_eq!(body["over_time"]["points"][2]["label"], json!("Mar 2026"));

    // An id the filter takes but no category is stored under drills into nothing.
    let upper = shopping.id.to_string().to_uppercase();
    let body = analysis(format!("?category_ids[]={upper}")).await;
    assert_eq!(body["summary"]["count"], json!(2));
    assert_eq!(body["by_category"], json!([]));

    Ok(())
}
