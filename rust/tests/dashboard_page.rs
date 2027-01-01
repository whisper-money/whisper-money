//! The dashboard page, its setup checklist, the dashboard API's spending figures and the services
//! behind them.

use app::enums::{AccountType, CategoryType, LabelSource};
use app::models::{Account, AccountBalance, Budget, BudgetPeriod, Category, ExchangeRate, Label, Transaction, User};
use app::services::cashflow_aggregate;
use app::services::period::Period;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

use crate::support::QueryLog;

async fn onboarded_user() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", timezone: "UTC" }).await
}

async fn checking(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, currency_code: "EUR", r#type: AccountType::Checking }).await
}

async fn expense_category(user: &User, name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense, name }).await
}

async fn movement(
    user: &User,
    account: &Account,
    category: Option<&Category>,
    amount: i64,
    transaction_date: Date,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        currency_code: "EUR",
        amount,
        transaction_date,
    })
    .await
}

/// A deferred prop as the page's follow-up request sends it.
async fn deferred_prop(app: &Application, user: &User, prop: &str) -> Value {
    let mut value = Value::Null;
    app.get("/dashboard")
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("dashboard")
        .missing(prop)
        .load_deferred_props()
        .await
        .satisfies(prop, |prop: Value| {
            value = prop;
            true
        });

    value
}

#[laravel::test]
async fn guests_are_sent_to_sign_up_from_the_dashboard(app: Application) {
    app.get("/dashboard")
        .await
        .assert_redirect_to("http://localhost/register");
}

#[laravel::test]
async fn the_system_dashboard_defers_every_card_to_one_follow_up_request(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;

    app.get("/dashboard")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("dashboard")
        .equals("defaultDashboardId", json!(null))
        .equals("selectedDashboard", json!(null))
        .equals("firstDashboardState", json!(null))
        .has("spendingWindow.from")
        .missing("forecastAlert")
        .deferred(
            "dashboard",
            &[
                "dashboards",
                "userWidgets",
                "widgetDefinitions",
                "monthlySummary",
                "setupChecklist",
                "netWorthEvolution",
                "topCategories",
                "topLabels",
                "cashflowSummary",
                "spendingLimit",
                "creditCardUsage",
                "monthlySavingsGoals",
                "monthlySavingsLastMonth",
            ],
        );

    Ok(())
}

#[laravel::test]
async fn top_categories_roll_child_spending_up_into_the_parent(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let food = expense_category(&user, "Food").await?;
    let groceries = create!(Category::factory().child_of(&food) { user_id: user.id, name: "Groceries" }).await?;
    let today = user.local_today();
    movement(&user, &account, Some(&food), -1000, today).await?;
    movement(&user, &account, Some(&groceries), -2000, today).await?;

    let card = deferred_prop(&app, &user, "topCategories").await;

    assert_eq!(card["categories"].as_array().map(Vec::len), Some(1));
    assert_eq!(card["categories"][0]["category"]["id"], json!(food.id));
    assert_eq!(card["categories"][0]["amount"], json!(3000));
    assert_eq!(card["categories"][0]["has_children"], json!(true));

    Ok(())
}

#[laravel::test]
async fn top_categories_add_up_to_the_cashflow_expense(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let food = expense_category(&user, "Food").await?;
    let estimate = create!(Label::factory().estimate() { user_id: user.id }).await?;
    let today = user.local_today();
    movement(&user, &account, Some(&food), -3000, today).await?;
    movement(&user, &account, Some(&food), -1000, today.first_of_month().yesterday()?).await?;
    movement(&user, &account, None, -1500, today).await?;
    movement(&user, &account, None, -500, today).await?;
    movement(&user, &account, None, 9000, today).await?;
    movement(&user, &account, Some(&food), -40000, today)
        .await?
        .attach_labels([estimate.id])
        .await?;

    let card = deferred_prop(&app, &user, "topCategories").await;

    assert_eq!(card["total"], json!(5000));
    assert_eq!(card["uncategorized"], json!({ "amount": 2000, "count": 2 }));
    assert_eq!(card["categories"][0]["amount"], json!(3000));
    assert_eq!(card["categories"][0]["previous_amount"], json!(1000));
    assert_eq!(card["period"]["from"], json!(today.first_of_month().to_string()));
    assert_eq!(card["leaves_out_estimates"], json!(true));

    Ok(())
}

#[laravel::test]
async fn top_labels_add_up_the_expenses_carrying_each_label(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let trip = create!(Label::factory() { user_id: user.id, name: "Trip" }).await?;
    let goal = create!(Label::factory() { user_id: user.id, source: LabelSource::SavingsGoal }).await?;
    let now = laravel::now().timestamp();
    let deleted = create!(Label::factory() { user_id: user.id, deleted_at: Some(now) }).await?;
    let today = user.local_today();
    movement(&user, &account, None, -1000, today)
        .await?
        .attach_labels([trip.id])
        .await?;
    movement(
        &user,
        &account,
        None,
        -400,
        today.saturating_sub(laravel::time::ToSpan::days(45)),
    )
    .await?
    .attach_labels([trip.id])
    .await?;
    movement(&user, &account, None, -700, today)
        .await?
        .attach_labels([goal.id, deleted.id])
        .await?;

    let labels = deferred_prop(&app, &user, "topLabels").await;

    assert_eq!(
        labels,
        json!([{
            "id": trip.id,
            "name": "Trip",
            "color": trip.color,
            "amount": 1000,
            "previous_amount": 400,
            "total_amount": 1000,
        }])
    );

    Ok(())
}

/// Each row converts at its day's rate before the owner's share of it is taken, in both periods:
/// USD 10.02 at 4 is EUR 2.51 and half of it 1.26, where half of it first would give 1.25.
#[laravel::test]
async fn top_labels_convert_a_partly_owned_foreign_account(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let euros = checking(&user).await?;
    let dollars =
        create!(Account::factory() { user_id: user.id, currency_code: "USD", ownership_percentage: 50 }).await?;
    let trip = create!(Label::factory() { user_id: user.id, name: "Trip" }).await?;
    let today = user.local_today();
    let earlier = today.saturating_sub(laravel::time::ToSpan::days(45));
    for (day, usd) in [(today, 4.0), (earlier, 2.0)] {
        create!(ExchangeRate::factory() { base_currency: "eur", date: day, rates: json!({ "usd": usd }) }).await?;
    }
    movement(&user, &euros, None, -1_000, today)
        .await?
        .attach_labels([trip.id])
        .await?;
    let groceries = expense_category(&user, "Groceries").await?;
    // Two identical rows make one group, counted twice, and the refund nets against both accounts.
    for (amount, day) in [(-1_002, today), (-1_002, today), (400, today), (-800, earlier)] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: dollars.id,
            category_id: Some(groceries.id),
            currency_code: "USD",
            amount,
            transaction_date: day,
        })
        .await?
        .attach_labels([trip.id])
        .await?;
    }

    let labels = deferred_prop(&app, &user, "topLabels").await;

    assert_eq!(labels[0]["amount"], json!(1_202));
    assert_eq!(labels[0]["previous_amount"], json!(200));

    Ok(())
}

#[laravel::test]
async fn an_archived_account_keeps_its_history_but_stops_counting(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let today = user.local_today();
    let archived_on = today.first_of_month().saturating_sub(laravel::time::ToSpan::months(3));
    let account = create!(Account::factory() {
        user_id: user.id,
        currency_code: "EUR",
        archived_at: Some(app::support::dates::utc(archived_on.at(0, 0, 0, 0))),
    })
    .await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: today.first_of_month().saturating_sub(laravel::time::ToSpan::months(12)),
        balance: 5000_i64,
    })
    .await?;

    let evolution = deferred_prop(&app, &user, "netWorthEvolution").await;
    let point = |month: Date| {
        evolution["data"]
            .as_array()
            .and_then(|points| {
                points
                    .iter()
                    .find(|point| point["month"] == month.strftime("%Y-%m").to_string())
            })
            .map(|point| point[account.id.to_string()].clone())
    };

    assert_eq!(
        point(archived_on.saturating_sub(laravel::time::ToSpan::months(1))),
        Some(json!(5000))
    );
    assert_eq!(point(archived_on), Some(json!(null)));
    assert_eq!(
        evolution["accounts"][account.id.to_string()]["tracked_since"],
        json!(
            today
                .first_of_month()
                .saturating_sub(laravel::time::ToSpan::months(12))
                .to_string()
        )
    );

    Ok(())
}

#[laravel::test]
async fn the_spending_limit_is_the_catch_all_budgets_period_in_progress(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = onboarded_user().await?;
    let budget = create!(Budget::factory().catch_all() { user_id: user.id }).await?;
    let period = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 11, 1),
        end_date: date(2026, 11, 30),
        allocated_amount: 50_000_i64,
    })
    .await?;

    let limit = deferred_prop(&app, &user, "spendingLimit").await;

    assert_eq!(
        limit,
        json!({ "budget_id": budget.id, "allocated": 50_000, "spent": 0, "days_left": 6 })
    );
    assert_eq!(period.budget_id, budget.id);

    Ok(())
}

#[laravel::test]
async fn the_setup_checklist_lists_what_is_left_and_hides_for_good(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR", name: "BBVA" }).await?;
    movement(&user, &account, None, -1000, date(2026, 11, 10)).await?;
    movement(&user, &account, None, -2000, date(2026, 11, 12)).await?;

    let checklist = deferred_prop(&app, &user, "setupChecklist").await;
    let step = |key: &str| {
        checklist["steps"]
            .as_array()
            .and_then(|steps| steps.iter().find(|step| step["key"] == key))
            .cloned()
    };

    assert_eq!(
        step("imported"),
        Some(json!({
            "key": "imported",
            "done": true,
            "count": 2,
            "first_date": "2026-11-10",
            "last_date": "2026-11-12",
            "accounts_count": 1,
            "account_name": "BBVA",
        }))
    );
    assert_eq!(
        step("spending_limit").map(|step| step["done"].clone()),
        Some(json!(false))
    );
    assert_eq!(
        step("categorize"),
        Some(json!({ "key": "categorize", "done": false, "count": 2 }))
    );
    assert_eq!(
        step("balance").map(|step| step["account"]["id"].clone()),
        Some(json!(account.id))
    );

    app.post("/dashboard/setup/dismiss")
        .acting_as(&user)
        .await
        .assert_no_content();
    let user = User::find(user.id).await?.expect("the user");

    assert!(user.dashboard_setup_dismissed_at.is_some());
    assert_eq!(deferred_prop(&app, &user, "setupChecklist").await, json!(null));

    Ok(())
}

#[laravel::test]
async fn an_estimate_only_dashboard_says_what_was_typed_in(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() {
        currency_code: "EUR",
        timezone: "UTC",
        onboarding_answers: Some(json!({ "spending_guess": 180_000 })),
    })
    .await?;
    let account = checking(&user).await?;
    let estimate = create!(Label::factory().estimate() { user_id: user.id }).await?;
    let rent = expense_category(&user, "Rent").await?;
    let food = expense_category(&user, "Food").await?;
    for (category, amount) in [(&food, -30_000), (&rent, -90_000), (&food, -10_000)] {
        movement(&user, &account, Some(category), amount, date(2026, 11, 1))
            .await?
            .attach_labels([estimate.id])
            .await?;
    }

    let mut state = Value::Null;
    app.get("/dashboard")
        .acting_as(&user)
        .await
        .assert_inertia()
        .satisfies("firstDashboardState", |prop: Value| {
            state = prop;
            true
        });

    assert_eq!(state["state"], json!("estimates"));
    assert_eq!(state["spending_guess"], json!(180_000));
    assert_eq!(state["estimates"]["month"], json!("2026-11"));
    assert_eq!(state["estimates"]["total"], json!(130_000));
    assert_eq!(state["estimates"]["account_id"], json!(account.id));
    assert_eq!(
        state["estimates"]["rows"],
        json!([{ "name": "Rent", "amount": 90_000 }, { "name": "Food", "amount": 40_000 }])
    );
    assert_eq!(deferred_prop(&app, &user, "setupChecklist").await, json!(null));

    Ok(())
}

#[laravel::test]
async fn monthly_spending_nets_refunds_in_expense_categories(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let food = expense_category(&user, "Food").await?;
    movement(&user, &account, Some(&food), -5000, date(2026, 3, 10)).await?;
    movement(&user, &account, Some(&food), 1500, date(2026, 3, 12)).await?;
    movement(&user, &account, Some(&food), -2000, date(2026, 2, 12)).await?;

    app.get("/api/dashboard/monthly-spending?from=2026-03-01&to=2026-03-31")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_exact_json(json!({ "current": 3500, "previous": 2000 }));

    Ok(())
}

#[laravel::test]
async fn top_categories_drill_into_a_parent_with_a_direct_node(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let food = expense_category(&user, "Food").await?;
    let groceries = create!(Category::factory().child_of(&food) { user_id: user.id, name: "Groceries" }).await?;
    movement(&user, &account, Some(&food), -1000, date(2026, 3, 10)).await?;
    movement(&user, &account, Some(&groceries), -2500, date(2026, 3, 11)).await?;

    let response = app
        .get(format!(
            "/api/dashboard/top-categories?from=2026-03-01&to=2026-03-31&parent={}",
            food.id
        ))
        .acting_as(&user)
        .await;
    response.assert_ok();
    let rows: Value = response.json();

    assert_eq!(rows[0]["category_id"], json!(groceries.id));
    assert_eq!(rows[0]["amount"], json!(2500));
    assert_eq!(rows[1]["category"]["name"], json!("Parent"));
    assert_eq!(rows[1]["is_direct"], json!(true));
    assert_eq!(rows[1]["total_amount"], json!(3500));

    app.get("/api/dashboard/top-categories?from=2026-03-01&to=2026-03-31&parent=nope")
        .header("Accept", "application/json")
        .acting_as(&user)
        .await
        .assert_unprocessable()
        .assert_json_path("errors.parent.0", "The parent field must be a valid UUID.");

    Ok(())
}

#[laravel::test]
async fn the_cashflow_summary_splits_income_expense_and_savings(_app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let food = expense_category(&user, "Food").await?;
    let salary = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Income }).await?;
    let savings = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Savings }).await?;
    movement(&user, &account, Some(&salary), 200_000, date(2026, 3, 1)).await?;
    movement(&user, &account, Some(&food), -50_000, date(2026, 3, 2)).await?;
    movement(&user, &account, None, -10_000, date(2026, 3, 3)).await?;
    movement(&user, &account, Some(&savings), -30_000, date(2026, 3, 4)).await?;

    let period = Period::new(date(2026, 3, 1), date(2026, 3, 31));
    let summary = cashflow_aggregate::summary(user.id, "EUR", period, period.previous()).await?;

    assert_eq!(
        summary["current"],
        json!({
            "income": 200_000,
            "expense": 60_000,
            "net": 140_000,
            "savings_rate": 70,
            "savings": 30_000,
            "investments": 0,
        })
    );
    assert_eq!(summary["previous"]["savings_rate"], json!(0));

    Ok(())
}

/// Accounts with their movements and balances.
async fn seed_accounts(user: &User, category: &Category, accounts: usize) -> laravel::Result<()> {
    for _ in 0..accounts {
        let account = checking(user).await?;
        for day in 1..=5 {
            movement(user, &account, Some(category), -1_000, date(2026, 9, day)).await?;
            create!(AccountBalance::factory() { account_id: account.id, balance_date: date(2026, 9, day) }).await?;
        }
    }

    Ok(())
}

/// What `/dashboard` answers an Inertia visit holding these once props, with the queries it ran.
async fn counted_visit(app: &Application, user: &User, held: &str) -> (Value, Vec<String>) {
    let queries = QueryLog::start();
    let response = app
        .get("/dashboard")
        .acting_as(user)
        .header("x-inertia", "true")
        .header("x-inertia-except-once-props", held)
        .await;
    response.assert_ok();

    (response.json(), queries.take())
}

#[laravel::test]
async fn the_dashboard_keeps_to_its_query_ceilings_however_many_accounts(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let category = expense_category(&user, "Groceries").await?;
    seed_accounts(&user, &category, 3).await?;

    let (page, first) = counted_visit(&app, &user, "").await;
    assert!(first.len() <= 22, "{}: {first:#?}", first.len());

    let held = page["onceProps"].as_object().expect("the once props");
    let held = held.keys().cloned().collect::<Vec<_>>().join(",");
    // Seen a moment ago by now, so this visit isn't recorded again.
    let user = user.fresh().await?.expect("the user");
    let (page, again) = counted_visit(&app, &user, &held).await;
    assert!(page["props"].get("categories").is_none());
    assert!(again.len() <= 8, "{}: {again:#?}", again.len());

    seed_accounts(&user, &category, 7).await?;
    let (_, more) = counted_visit(&app, &user, "").await;
    // The three queries that recorded the first visit don't run in this one.
    assert_eq!(more.len(), first.len() - 3, "{more:#?}");

    Ok(())
}

/// Since when each account's balance is known, and since when one was recorded: the first movement
/// counts when it comes before the first balance.
#[laravel::test]
async fn each_account_tells_since_when_it_is_tracked(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = onboarded_user().await?;
    let (jan, aug, sep, dec) = (
        date(2024, 1, 10),
        date(2026, 8, 5),
        date(2026, 9, 9),
        date(2026, 12, 20),
    );
    for (balances, movements, balance_since, tracked_since) in [
        (vec![jan, aug], vec![sep], Some(jan), Some(jan)),
        (vec![sep], vec![aug, jan], Some(sep), Some(jan)),
        (vec![aug, sep], vec![date(2026, 8, 20)], Some(aug), Some(aug)),
        // Only a balance to come, and none at all.
        (vec![dec], vec![sep], Some(dec), Some(sep)),
        (vec![], vec![jan], None, None),
    ] {
        let account = checking(&user).await?;
        for day in balances {
            create!(AccountBalance::factory() { account_id: account.id, balance_date: day }).await?;
        }
        for day in movements {
            movement(&user, &account, None, -1_000, day).await?;
        }

        let evolution = deferred_prop(&app, &user, "netWorthEvolution").await;
        let config = &evolution["accounts"][account.id.to_string()];
        let text = |day: Option<Date>| json!(day.map(|day| day.to_string()));
        assert_eq!(config["balance_since"], text(balance_since));
        assert_eq!(config["tracked_since"], text(tracked_since));
    }

    Ok(())
}

/// Estimates and deleted movements are no import, and a deleted account's movements still are.
#[laravel::test]
async fn the_setup_checklist_counts_what_was_imported_and_where(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = onboarded_user().await?;
    let now = laravel::now().timestamp();
    let bank = create!(Account::factory() { user_id: user.id, name: "BBVA", deleted_at: Some(now) }).await?;
    let (typed, emptied) = (checking(&user).await?, checking(&user).await?);
    movement(&user, &bank, None, -1_000, date(2026, 10, 10)).await?;
    let label = create!(Label::factory().estimate() { user_id: user.id, deleted_at: Some(now) }).await?;
    movement(&user, &typed, None, -9_000, date(2026, 9, 1))
        .await?
        .attach_labels([label.id])
        .await?;
    let mut deleted = movement(&user, &emptied, None, -9_000, date(2026, 9, 1)).await?;
    update!(deleted { deleted_at: Some(now) }).await?;
    let stranger = onboarded_user().await?;
    movement(&stranger, &checking(&stranger).await?, None, -9_000, date(2026, 9, 1)).await?;

    let one = deferred_prop(&app, &user, "setupChecklist").await;
    movement(&user, &typed, None, -2_000, date(2026, 11, 12)).await?;
    let two = deferred_prop(&app, &user, "setupChecklist").await;

    for (checklist, count, last_date, accounts_count, account_name) in
        [(one, 1, "2026-10-10", 1, Some("BBVA")), (two, 2, "2026-11-12", 2, None)]
    {
        let steps = checklist["steps"].as_array().expect("the steps");
        assert_eq!(
            steps[0],
            json!({
                "key": "imported",
                "done": true,
                "count": count,
                "first_date": "2026-10-10",
                "last_date": last_date,
                "accounts_count": accounts_count,
                "account_name": account_name,
            })
        );
        let categorize = steps.iter().find(|step| step["key"] == "categorize");
        assert_eq!(categorize.map(|step| &step["count"]), Some(&json!(count)));
    }

    Ok(())
}

/// Both cards come from one read of the two months: the cashflow counts the onboarding estimates,
/// and the spending by category leaves them out.
#[laravel::test]
async fn only_the_cashflow_card_counts_the_estimates(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-24T12:00:00Z".parse::<Timestamp>()?);
    let user = onboarded_user().await?;
    let account = checking(&user).await?;
    let groceries = expense_category(&user, "Groceries").await?;
    let now = laravel::now().timestamp();
    let estimate = create!(Label::factory().estimate() { user_id: user.id, deleted_at: Some(now) }).await?;
    for (month, real, typed) in [(11, -1_000, -9_000), (10, -300, -7_000)] {
        movement(&user, &account, Some(&groceries), real, date(2026, month, 5)).await?;
        movement(&user, &account, Some(&groceries), typed, date(2026, month, 5))
            .await?
            .attach_labels([estimate.id])
            .await?;
    }

    let queries = QueryLog::start();
    let summary = deferred_prop(&app, &user, "cashflowSummary").await;
    let reads = queries.take();
    let card = deferred_prop(&app, &user, "topCategories").await;

    assert_eq!(summary["current"]["expense"], json!(10_000));
    assert_eq!(summary["previous"]["expense"], json!(7_300));
    assert_eq!(card["total"], json!(1_000));
    assert_eq!(card["categories"][0]["amount"], json!(1_000));
    assert_eq!(card["categories"][0]["previous_amount"], json!(300));
    assert_eq!(reads.iter().filter(|sql| sql.contains("`amount_sign`")).count(), 1);

    Ok(())
}
