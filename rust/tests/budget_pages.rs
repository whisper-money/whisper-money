//! `App\Http\Controllers\BudgetController`: the budget pages, their writes and the Planning
//! reorder (`BudgetTest.php`, `PlanningReorderTest.php`).

use app::enums::CategoryType;
use app::models::{Account, Budget, BudgetPeriod, BudgetTransaction, Category, Label, SavingsGoal, Transaction, User};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

async fn planner() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", timezone: "UTC" }).await
}

fn show_url(budget_id: impl std::fmt::Display) -> String {
    format!("http://localhost/budgets/{budget_id}")
}

#[laravel::test]
async fn budget_pages_create_edit_archive_and_delete_a_budget(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let _queue = laravel::queue::fake();
    let user = planner().await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;

    let created = app
        .post("/budgets")
        .acting_as(&user)
        .json(json!({
            "name": "Groceries",
            "period_type": "monthly",
            "period_start_day": 1,
            "rollover_type": "reset",
            "allocated_amount": 40_000,
            "category_ids": [category.id],
        }))
        .await;
    let budget = Budget::query().filter(Budget::user_id.eq(user.id)).sole().await?;
    created.assert_redirect_to(show_url(budget.id));

    app.get(format!("/budgets/{}", budget.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("budgets/show")
        .satisfies("budget", |budget: Value| {
            budget["categories"][0]["id"] == category.id.to_string()
        })
        .satisfies("currentPeriod", |period: Value| {
            period["start_date"] == "2026-10-01" && period["allocated_amount"] == 40_000
        })
        .satisfies("previousPeriod", |period: Value| period["start_date"] == "2026-09-01")
        .satisfies("nextPeriod", |period: Value| period.is_null());

    app.patch(format!("/budgets/{}", budget.id))
        .acting_as(&user)
        .json(json!({ "name": "Food", "allocated_amount": 50_000 }))
        .await
        .assert_redirect_to(show_url(budget.id));
    app.get("/budgets")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("budgets/index")
        .satisfies("budgets", |budgets: Vec<Value>| {
            budgets.len() == 1 && budgets[0]["name"] == "Food" && budgets[0]["periods"][0]["allocated_amount"] == 50_000
        });

    app.post(format!("/budgets/{}/archive", budget.id))
        .acting_as(&user)
        .await
        .assert_redirect_to(show_url(budget.id));
    assert!(Budget::find(budget.id).await?.unwrap().archived_at.is_some());

    app.delete(format!("/budgets/{}", budget.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/budgets");
    app.get(format!("/budgets/{}", budget.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn budget_store_reports_the_rules_and_the_tracking_checks_together(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let user = planner().await?;
    let stranger = planner().await?;
    let foreign = create!(Label::factory() { user_id: stranger.id }).await?;

    app.post("/budgets")
        .acting_as(&user)
        .json(json!({ "name": "Nothing", "period_type": "monthly", "rollover_type": "reset" }))
        .await
        .assert_invalid_messages(&[
            ("allocated_amount", "The allocated amount field is required."),
            ("selection", "You must select at least one category or label."),
        ]);
    app.post("/budgets")
        .acting_as(&user)
        .json(json!({
            "name": "Theirs",
            "period_type": "monthly",
            "rollover_type": "reset",
            "allocated_amount": 100,
            "label_ids": [foreign.id],
        }))
        .await
        .assert_invalid_messages(&[("label_ids.0", "The selected label_ids.0 is invalid.")]);

    let catch_all = json!({
        "name": "Everything else",
        "period_type": "monthly",
        "rollover_type": "reset",
        "allocated_amount": 100,
        "is_catch_all": true,
    });
    app.post("/budgets")
        .acting_as(&user)
        .json(catch_all.clone())
        .await
        .assert_redirect();
    app.post("/budgets")
        .acting_as(&user)
        .json(catch_all)
        .await
        .assert_invalid_messages(&[("is_catch_all", "You already have a catch-all budget.")]);

    Ok(())
}

#[laravel::test]
async fn planning_reorder_numbers_budgets_and_goals_and_refuses_another_users(app: Application) -> laravel::Result<()> {
    let user = planner().await?;
    let stranger = planner().await?;
    let budget = create!(Budget::factory() { user_id: user.id }).await?;
    let goal = create!(SavingsGoal::factory() { user_id: user.id }).await?;
    let theirs = create!(Budget::factory() { user_id: stranger.id }).await?;

    app.patch("/planning/reorder")
        .acting_as(&user)
        .json(json!({ "items": [{ "type": "goal", "id": goal.id }, { "type": "budget", "id": theirs.id }] }))
        .await
        .assert_invalid_messages(&[("items.1.id", "The selected id is invalid.")]);

    app.patch("/planning/reorder")
        .acting_as(&user)
        .json(json!({ "items": [{ "type": "goal", "id": goal.id }, { "type": "budget", "id": budget.id }] }))
        .await
        .assert_redirect();
    assert_eq!(SavingsGoal::find(goal.id).await?.unwrap().position, Some(0));
    assert_eq!(Budget::find(budget.id).await?.unwrap().position, Some(1));

    app.get(format!("/budgets/{}", theirs.id))
        .acting_as(&user)
        .await
        .assert_forbidden();

    Ok(())
}

/// The edit writes only what differs, as `$budget->update()` of a model left clean saves nothing:
/// a catch-all sent `fixed` stays variable and untouched, `updated_at` included, while a start day
/// cleared is written.
#[laravel::test]
async fn budget_pages_edit_writes_only_what_changes(app: Application) -> laravel::Result<()> {
    let user = planner().await?;
    let long_ago: Timestamp = "2026-01-01T00:00:00Z".parse()?;
    let catch_all = create!(Budget::factory().monthly() {
        user_id: user.id,
        is_catch_all: true,
        updated_at: Some(long_ago),
    })
    .await?;

    app.patch(format!("/budgets/{}", catch_all.id))
        .acting_as(&user)
        .json(json!({ "expense_type": "fixed", "name": catch_all.name.clone() }))
        .await
        .assert_redirect_to(show_url(catch_all.id));
    let kept = Budget::find_or_fail(catch_all.id).await?;
    assert_eq!(kept.updated_at, Some(long_ago));
    assert_eq!(kept.expense_type, app::enums::BudgetExpenseType::Variable);

    app.patch(format!("/budgets/{}", catch_all.id))
        .acting_as(&user)
        .json(json!({ "period_start_day": null }))
        .await
        .assert_redirect_to(show_url(catch_all.id));
    let cleared = Budget::find_or_fail(catch_all.id).await?;
    assert_eq!(cleared.period_start_day, None);
    assert_ne!(cleared.updated_at, Some(long_ago));

    Ok(())
}

/// A budget over `category` made on the form, its history backfilled by the (sync) queue: its
/// previous and its current period.
async fn backfilled_budget(app: &Application, user: &User, category: &Category) -> laravel::Result<Vec<BudgetPeriod>> {
    app.post("/budgets")
        .acting_as(user)
        .json(json!({
            "name": category.name.clone(),
            "period_type": "monthly",
            "period_start_day": 1,
            "category_ids": [category.id],
            "rollover_type": "reset",
            "allocated_amount": 100_000,
        }))
        .await
        .assert_redirect();
    let budget = Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::name.eq(category.name.clone()))
        .sole()
        .await?;

    budget.periods().order_by(BudgetPeriod::start_date).get().await
}

async fn expense_on(user: &User, category: &Category, day: Date) -> laravel::Result<Transaction> {
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;

    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: Some(category.id),
        currency_code: "EUR",
        transaction_date: day,
        amount: -4_000,
    })
    .await
}

async fn periods_of(transaction: &Transaction) -> laravel::Result<Vec<Uuid>> {
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(transaction.id))
        .pluck(BudgetTransaction::budget_period_id)
        .await
}

#[laravel::test]
async fn a_new_budget_takes_in_the_previous_periods_transactions_for_comparison(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let user = planner().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let september = expense_on(&user, &category, date(2026, 9, 1)).await?;

    let periods = backfilled_budget(&app, &user, &category).await?;

    assert_eq!(periods[0].start_date, date(2026, 9, 1));
    assert_eq!(periods_of(&september).await?, [periods[0].id]);

    Ok(())
}

#[laravel::test]
async fn a_new_budget_takes_in_the_first_and_the_last_day_of_its_period(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let user = planner().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let first = expense_on(&user, &category, date(2026, 10, 1)).await?;
    let last = expense_on(&user, &category, date(2026, 10, 31)).await?;

    let periods = backfilled_budget(&app, &user, &category).await?;

    assert_eq!(periods_of(&first).await?, [periods[1].id]);
    assert_eq!(periods_of(&last).await?, [periods[1].id]);

    Ok(())
}

#[laravel::test]
async fn new_budgets_each_take_in_only_their_own_transactions(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let user = planner().await?;
    let food = create!(Category::factory() { user_id: user.id }).await?;
    let rent = create!(Category::factory() { user_id: user.id }).await?;
    let meal = expense_on(&user, &food, date(2026, 10, 1)).await?;
    let lease = expense_on(&user, &rent, date(2026, 10, 2)).await?;

    let food_periods = backfilled_budget(&app, &user, &food).await?;
    let rent_periods = backfilled_budget(&app, &user, &rent).await?;

    assert_eq!(periods_of(&meal).await?, [food_periods[1].id]);
    assert_eq!(periods_of(&lease).await?, [rent_periods[1].id]);

    Ok(())
}
