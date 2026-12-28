//! `/api/v1/analytics/*`: what the PHP suite (`tests/Feature/Api/V1/AnalyticsTest.php`,
//! `DashboardFiguresTest.php`) can't check against this app.

use app::enums::CategoryType;
use app::models::{Account, Category, ExchangeRate, Label, PersonalAccessToken, Transaction, User};
use laravel::http::client;
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::{Value, json};

use crate::mcp::{call_with, text};

async fn reader(user: &User) -> laravel::Result<String> {
    let (_, plain) = PersonalAccessToken::issue(user, "api", vec!["api:read".to_owned()], None).await?;

    Ok(format!("Bearer {plain}"))
}

/// A child's spending rolls up into its parent at the top level, and drilling into the parent
/// ranks the child and what sits on the parent itself. Another user's spending in the same
/// category tree never counts, nor does a refund that nets a category below zero.
#[laravel::test]
async fn spending_by_category_rolls_children_up_and_drills_into_a_parent(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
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
            currency_code: "EUR",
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

/// EUR 10.00 + USD 20.00 at 1.10 is EUR 28.18, in the API, in the MCP tool and in `get_cashflow`.
#[laravel::test]
async fn spending_by_category_is_in_the_users_currency_as_the_cashflow_is(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let day = date(2026, 10, 10);
    create!(ExchangeRate {
        base_currency: "eur",
        date: day,
        rates: json!({ "usd": 1.1 })
    })
    .await?;
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    let food = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    for (currency_code, amount) in [("EUR", -1_000), ("USD", -2_000)] {
        let account = create!(Account::factory() { user_id: user.id, currency_code }).await?;
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(food.id),
            currency_code,
            amount: amount,
            transaction_date: day,
        })
        .await?;
    }

    app.get("/api/v1/analytics/spending-by-category?from=2026-10-01&to=2026-10-31")
        .header("authorization", reader(&user).await?)
        .await
        .assert_ok()
        .assert_json_path("data.currency", json!("EUR"))
        .assert_json_path("data.total", json!(2_818))
        .assert_json_path("data.categories.0.amount", json!(2_818));

    let mut answers = Vec::new();
    for tool in ["spending_by_category", "get_cashflow"] {
        let params = json!({ "name": tool, "arguments": { "from": "2026-10-01", "to": "2026-10-31" } });
        let result = call_with(&app, &user, &["mcp:read"], params).await?;
        answers.push(serde_json::from_str::<Value>(text(&result))?);
    }
    assert_eq!(answers[0]["categories"][0]["amount"], json!(2_818));
    assert_eq!(answers[1]["sankey"]["expense_categories"][0]["amount"], json!(2_818));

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

/// EUR 10.00 and USD 20.00 at 1 EUR = 1.10 USD are EUR 28.18, in the API and the MCP tool alike. The
/// period before converts too, at its own day's rate, and a movement counts under both its labels.
#[laravel::test]
async fn spending_by_label_converts_to_the_users_currency(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    let trip = create!(Label::factory() { user_id: user.id, name: "Trip" }).await?;
    let work = create!(Label::factory() { user_id: user.id, name: "Work" }).await?;
    for (day, usd) in [(date(2026, 9, 10), 1.25), (date(2026, 10, 10), 1.10)] {
        create!(ExchangeRate::factory() { base_currency: "eur", date: day, rates: json!({ "usd": usd }) }).await?;
    }
    for (currency, amount, day, labels) in [
        ("EUR", -1_000, date(2026, 10, 10), vec![trip.id]),
        ("USD", -2_000, date(2026, 10, 10), vec![trip.id, work.id]),
        ("USD", -500, date(2026, 9, 10), vec![trip.id]),
    ] {
        let account = create!(Account::factory() { user_id: user.id, currency_code: currency }).await?;
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: None,
            currency_code: currency,
            amount: amount,
            transaction_date: day,
        })
        .await?
        .attach_labels(labels)
        .await?;
    }
    let bearer = reader(&user).await?;

    let response = app
        .get("/api/v1/analytics/spending-by-label?from=2026-10-01&to=2026-10-31")
        .header("authorization", &bearer)
        .await;
    response.assert_ok();
    let api: Value = serde_json::from_str(&response.text())?;
    let arguments = json!({ "from": "2026-10-01", "to": "2026-10-31" });
    let params = json!({ "name": "spending_by_label", "arguments": arguments });
    let mcp: Value = serde_json::from_str(text(&call_with(&app, &user, &["mcp:read"], params).await?))?;

    for answer in [&api["data"], &mcp] {
        assert_eq!(answer["currency"], "EUR");
        assert_eq!(answer["total"], 4_636);
        let spent: Vec<_> = answer["labels"]
            .as_array()
            .expect("labels")
            .iter()
            .map(|label| (&label["name"], &label["amount"], &label["previous_amount"]))
            .collect();
        assert_eq!(
            spent,
            [
                (&json!("Trip"), &json!(2_818), &json!(400)),
                (&json!("Work"), &json!(1_818), &json!(0)),
            ]
        );
    }

    Ok(())
}
