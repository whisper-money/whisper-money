//! `App\Http\Controllers\SavingsGoalController`: a goal's page and its writes.

use app::enums::AccountType;
use app::models::{Account, Category, SavingsGoal, Transaction, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::{Value, json};

use crate::support::QueryLog;

async fn savings_user() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", timezone: "UTC" }).await
}

async fn checking(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await
}

fn show_url(goal_id: impl std::fmt::Display) -> String {
    format!("http://localhost/savings-goals/{goal_id}")
}

#[laravel::test]
async fn savings_goal_pages_create_link_and_archive_a_goal(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let queue = laravel::queue::fake();
    let user = savings_user().await?;
    let checking = checking(&user).await?;

    let created = app
        .post("/savings-goals")
        .acting_as(&user)
        .json(json!({ "name": "New car", "target_amount": 500_000, "target_date": "2027-10-01" }))
        .await;
    let goal = SavingsGoal::query()
        .filter(SavingsGoal::user_id.eq(user.id))
        .sole()
        .await?;
    created.assert_redirect_to(show_url(goal.id));
    assert_eq!(goal.name, "New car");
    assert_eq!(goal.target_amount, 500_000);

    let contribution = create!(Transaction::factory() {
        user_id: user.id,
        account_id: checking.id,
        currency_code: "EUR",
        amount: -20_000,
        transaction_date: date(2026, 10, 9),
    })
    .await?;
    app.put(format!("/savings-goals/{}/transactions", goal.id))
        .acting_as(&user)
        .json(json!({ "transaction_ids": [contribution.id] }))
        .await
        .assert_redirect_to(show_url(goal.id));
    queue.assert_pushed::<app::jobs::ReassignTransactionsToBudgets>();

    app.get(format!("/savings-goals/{}", goal.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("savings-goals/show")
        .satisfies("savingsGoal", |goal: Value| goal["label"]["name"] == "New car")
        .satisfies("transactions", |rows: Vec<Value>| {
            rows.len() == 1 && rows[0]["pivot"].is_object()
        })
        .satisfies("stats", |stats: Value| stats["saved"] == 20_000)
        .satisfies("monthly", |monthly: Value| monthly.is_null());

    app.post(format!("/savings-goals/{}/archive", goal.id))
        .acting_as(&user)
        .await
        .assert_redirect_to(show_url(goal.id));
    let archived = SavingsGoal::find(goal.id).await?.unwrap();
    assert_eq!(archived.archived_saved_amount, Some(20_000));
    app.patch(format!("/savings-goals/{}", goal.id))
        .acting_as(&user)
        .json(json!({ "name": "Other car" }))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn savings_goal_forms_refuse_what_php_refuses(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let user = savings_user().await?;
    let goal = SavingsGoal::factory().monthly(30_000).recycle(&user).create().await?;

    app.post("/savings-goals")
        .acting_as(&user)
        .json(json!({ "name": "Holidays", "kind": "monthly", "monthly_target_type": "income_rate", "monthly_target_rate": "1e1" }))
        .await
        .assert_invalid(&["monthly_target_rate"]);
    app.post("/savings-goals")
        .acting_as(&user)
        .json(json!({ "name": "Holidays", "target_amount": 0, "count_current_balance": "true" }))
        .await
        .assert_invalid_messages(&[
            ("target_amount", "The target amount must be at least €0.01."),
            ("count_current_balance", "must be true or false"),
        ]);
    app.patch(format!("/savings-goals/{}", goal.id))
        .acting_as(&user)
        .json(json!({ "kind": "one_off", "monthly_target_amount": 45_000 }))
        .await
        .assert_invalid(&["kind", "monthly_target_type"]);
    app.put(format!("/savings-goals/{}/counting", goal.id))
        .acting_as(&user)
        .json(json!({ "count_current_balance": false }))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_link_dialog_can_widen_the_recent_transactions_window_up_to_a_cap(app: Application) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = create!(SavingsGoal::factory() { user_id: user.id }).await?;
    let account = checking(&user).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    for _ in 0..55 {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            amount: -1_000,
        })
        .await?;
    }
    let page = async |query: &str| {
        app.get(format!("/savings-goals/{}{query}", goal.id))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
    };

    // Garbage falls back to the default page rather than to an unbounded query.
    for (query, shown) in [("", 50), ("?recent=100", 55), ("?recent=nonsense", 50)] {
        page(query)
            .await
            .equals("recentPageSize", 50)
            .reload_only(&["recentTransactions"])
            .await
            .has_count("recentTransactions", shown);
    }

    // Asking past the cap is clamped to it, which only the query itself can show without seeding
    // hundreds of rows.
    let log = QueryLog::start();
    page("?recent=10000").await.reload_only(&["recentTransactions"]).await;
    let queries = log.take();
    assert!(queries.iter().any(|sql| sql.contains("limit 500")), "{queries:#?}");

    Ok(())
}
