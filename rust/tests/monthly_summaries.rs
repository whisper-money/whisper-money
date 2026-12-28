//! The monthly summary: the figures its builder freezes (`SummaryBuilderTest.php`) and the card it
//! earns (`CardPickerTest.php`).

use app::enums::{AccountType, CategoryType, MonthlySummaryCard};
use app::models::{
    Account, AccountBalance, BankingConnection, Budget, BudgetPeriod, Category, ExchangeRate, MonthlySummary,
    SavingsGoal, Transaction, User, UserSetting,
};
use app::services::monthly_summary::{builder, card_picker, has_history_before};
use app::services::savings_goals::periods::{self, Targets};
use app::support::dates::utc;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

/// February 2026 is the month that closed.
const MONTH: Date = date(2026, 2, 1);

fn closed_march_tenth(app: &Application) {
    app.travel_to("2026-03-10T09:00:00Z".parse::<Timestamp>().unwrap());
}

async fn reader() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", timezone: Some("Europe/Madrid") }).await
}

async fn checking(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, currency_code: "EUR", r#type: AccountType::Checking }).await
}

async fn category(user: &User, kind: CategoryType, name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: kind, name }).await
}

async fn book(account: &Account, category: Option<&Category>, amount: i64, month: Date) -> laravel::Result<()> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        currency_code: "EUR",
        amount,
        transaction_date: month.saturating_add(4.days()),
    })
    .await?;

    Ok(())
}

/// A transaction in a category of its own, five days into the month.
async fn monthly_transaction(
    account: &Account,
    user: &User,
    amount: i64,
    kind: CategoryType,
    name: &str,
    month: Date,
) -> laravel::Result<()> {
    let category = category(user, kind, name).await?;
    book(account, Some(&category), amount, month).await
}

async fn build(user: &User) -> laravel::Result<Value> {
    builder::build(user, MONTH, true).await
}

#[laravel::test]
async fn the_summary_reports_income_spending_and_the_savings_rate(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    monthly_transaction(&account, &user, 385_000, CategoryType::Income, "Salary", MONTH).await?;
    monthly_transaction(&account, &user, -248_195, CategoryType::Expense, "Housing", MONTH).await?;

    let payload = build(&user).await?;

    assert_eq!(payload["cashflow"]["income"], 385_000);
    assert_eq!(payload["cashflow"]["expense"], 248_195);
    assert_eq!(payload["cashflow"]["net"], 136_805);
    assert_eq!(payload["cashflow"]["savings_rate"], 35.5);
    assert_eq!(payload["period"], "2026-02");
    assert_eq!(payload["currency"], "EUR");

    Ok(())
}

#[laravel::test]
async fn the_summary_leaves_loans_out_of_net_worth_unless_opted_in(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let end = MONTH.last_of_month();
    let account = checking(&user).await?;
    let loan = create!(Account::factory().loan() { user_id: user.id, currency_code: "EUR" }).await?;
    create!(AccountBalance::factory() { account_id: account.id, balance: 500_000_i64, balance_date: end }).await?;
    create!(AccountBalance::factory() { account_id: loan.id, balance: 200_000_i64, balance_date: end }).await?;

    let mut setting =
        create!(UserSetting::factory() { user_id: user.id, include_loans_in_net_worth_chart: true }).await?;
    assert_eq!(build(&user).await?["net_worth"]["current"], 300_000);

    laravel::model::update!(setting {
        include_loans_in_net_worth_chart: false
    })
    .await?;
    assert_eq!(build(&user).await?["net_worth"]["current"], 500_000);

    Ok(())
}

#[laravel::test]
async fn the_summary_counts_the_streak_of_months_in_the_black(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    for ago in 0..3 {
        let month = MONTH.saturating_sub(ago.months());
        monthly_transaction(
            &account,
            &user,
            300_000,
            CategoryType::Income,
            &format!("In {ago}"),
            month,
        )
        .await?;
        monthly_transaction(
            &account,
            &user,
            -100_000,
            CategoryType::Expense,
            &format!("Out {ago}"),
            month,
        )
        .await?;
    }
    let red = MONTH.saturating_sub(3.months());
    monthly_transaction(&account, &user, 100_000, CategoryType::Income, "In red", red).await?;
    monthly_transaction(&account, &user, -300_000, CategoryType::Expense, "Out red", red).await?;

    assert_eq!(build(&user).await?["streak_months"], 3);

    Ok(())
}

#[laravel::test]
async fn the_summary_counts_a_streak_past_the_twelve_months_it_carries(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    let salary = category(&user, CategoryType::Income, "Salary").await?;
    let rent = category(&user, CategoryType::Expense, "Rent").await?;
    for ago in 0..15 {
        let month = MONTH.saturating_sub(ago.months());
        book(&account, Some(&salary), 300_000, month).await?;
        book(&account, Some(&rent), -100_000, month).await?;
    }
    let red = MONTH.saturating_sub(15.months());
    book(&account, Some(&salary), 100_000, red).await?;
    book(&account, Some(&rent), -300_000, red).await?;

    assert_eq!(build(&user).await?["streak_months"], 15);

    Ok(())
}

#[laravel::test]
async fn the_summary_names_the_three_biggest_categories(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    monthly_transaction(&account, &user, -60_000, CategoryType::Expense, "Housing", MONTH).await?;
    monthly_transaction(&account, &user, -30_000, CategoryType::Expense, "Groceries", MONTH).await?;
    monthly_transaction(&account, &user, -10_000, CategoryType::Expense, "Restaurants", MONTH).await?;

    let categories = build(&user).await?["categories"].clone();

    assert_eq!(categories["total"], 100_000);
    assert_eq!(categories["top_share"], 100);
    let names: Vec<&Value> = categories["top"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["name"])
        .collect();
    assert_eq!(names, [&json!("Housing"), &json!("Groceries"), &json!("Restaurants")]);
    assert_eq!(categories["top"][0]["share"], 60);

    Ok(())
}

#[laravel::test]
async fn the_summary_measures_categories_against_everything_spent(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    monthly_transaction(&account, &user, 100_000, CategoryType::Income, "Salary", MONTH).await?;
    monthly_transaction(&account, &user, -20_000, CategoryType::Expense, "Housing", MONTH).await?;
    book(&account, None, -60_000, MONTH).await?;

    let payload = build(&user).await?;

    assert_eq!(payload["categories"]["total"], 80_000);
    assert_eq!(payload["categories"]["top"][0]["share"], 25);
    assert_eq!(
        payload["todos"]["uncategorised"],
        json!({ "count": 1, "amount": 60_000 })
    );

    Ok(())
}

/// EUR 10.00 + USD 20.00 at 1.10, in the closed month and, for the drop, twice that the month before.
#[laravel::test]
async fn the_summary_converts_each_categorys_spending(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let _http = client::fake();
    let user = reader().await?;
    let euros = checking(&user).await?;
    let dollars =
        create!(Account::factory() { user_id: user.id, currency_code: "USD", r#type: AccountType::Checking }).await?;
    let food = category(&user, CategoryType::Expense, "Food").await?;
    for (month, times) in [(MONTH, 1), (date(2026, 1, 1), 2)] {
        let day = month.saturating_add(4.days());
        create!(ExchangeRate {
            base_currency: "eur",
            date: day,
            rates: json!({ "usd": 1.1 })
        })
        .await?;
        for _ in 0..times {
            book(&euros, Some(&food), -1_000, month).await?;
            create!(Transaction::factory() {
                user_id: user.id,
                account_id: dollars.id,
                category_id: Some(food.id),
                currency_code: "USD",
                amount: -2_000,
                transaction_date: day,
            })
            .await?;
        }
    }

    let payload = build(&user).await?;

    assert_eq!(payload["categories"]["total"], 2_818);
    assert_eq!(payload["categories"]["top"][0]["amount"], 2_818);
    assert_eq!(payload["categories"]["top"][0]["share"], 100);
    assert_eq!(payload["biggest_drop"]["name"], "Food");
    assert_eq!(payload["biggest_drop"]["previous_amount"], 5_636);

    Ok(())
}

#[laravel::test]
async fn the_summary_picks_the_biggest_drop_in_money(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    let previous = MONTH.saturating_sub(1.month());
    let stamps = category(&user, CategoryType::Expense, "Stamps").await?;
    let restaurants = category(&user, CategoryType::Expense, "Restaurants").await?;
    for (category, now, before) in [(&stamps, -1_000, -10_000), (&restaurants, -80_000, -100_000)] {
        book(&account, Some(category), now, MONTH).await?;
        book(&account, Some(category), before, previous).await?;
    }

    let drop = build(&user).await?["biggest_drop"].clone();

    assert_eq!(
        drop,
        json!({ "name": "Restaurants", "amount": 80_000, "previous_amount": 100_000, "change_percent": -20 })
    );

    Ok(())
}

#[laravel::test]
async fn a_first_month_has_nothing_to_compare_against(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = checking(&user).await?;
    monthly_transaction(&account, &user, 100_000, CategoryType::Income, "Salary", MONTH).await?;

    let payload = build(&user).await?;

    assert_eq!(payload["has_history"], false);
    assert!(payload["biggest_drop"].is_null());
    assert!(!has_history_before(user.id, MONTH).await?);

    Ok(())
}

#[laravel::test]
async fn the_summary_carries_account_names_but_no_descriptions(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        currency_code: "EUR",
        name: "Salary account",
        r#type: AccountType::Checking,
    })
    .await?;
    monthly_transaction(&account, &user, -1_000, CategoryType::Expense, "Housing", MONTH).await?;

    let payload = build(&user).await?;

    assert!(payload["account_names"][0].as_str().unwrap().contains("Salary account"));
    assert!(!payload.to_string().contains("description"));

    Ok(())
}

#[laravel::test]
async fn the_summary_names_only_accounts_still_open_when_the_month_closed(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let live = create!(Account::factory() { user_id: user.id, name: "Salary account", currency_code: "EUR" }).await?;
    let at = |day: Date| utc(day.at(0, 0, 0, 0));
    for (name, archived_at) in [
        ("Old savings", at(MONTH.saturating_sub(2.months()))),
        ("Closed mid month", at(MONTH.saturating_add(10.days()))),
        ("Archived later", at(MONTH.saturating_add(1.month()))),
        ("Closed on the last day", utc(MONTH.last_of_month().at(23, 59, 59, 0))),
    ] {
        create!(Account::factory() {
            user_id: user.id,
            name,
            currency_code: "EUR",
            r#type: AccountType::Savings,
            archived_at: Some(archived_at),
        })
        .await?;
    }
    monthly_transaction(&live, &user, -1_000, CategoryType::Expense, "Housing", MONTH).await?;

    let names = build(&user).await?["account_names"].to_string();

    assert!(names.contains("Salary account") && names.contains("Archived later"));
    assert!(!names.contains("Old savings") && !names.contains("Closed mid month"));
    assert!(!names.contains("Closed on the last day"));

    Ok(())
}

#[laravel::test]
async fn the_summary_counts_budgets_rather_than_their_periods(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let budget = create!(Budget::factory().weekly() { user_id: user.id, name: "Groceries" }).await?;
    for week in 0..4 {
        let start = MONTH.saturating_add((week * 7).days());
        create!(BudgetPeriod::factory() {
            budget_id: budget.id,
            start_date: start,
            end_date: start.saturating_add(6.days()),
            allocated_amount: 5_000,
        })
        .await?;
    }

    let budgets = build(&user).await?["budgets"].clone();

    assert_eq!(budgets, json!({ "total": 1, "met": 1, "overspent": [] }));

    Ok(())
}

#[laravel::test]
async fn the_summary_judges_only_periods_that_closed_inside_the_month(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let yearly = create!(Budget::factory().yearly() { user_id: user.id, name: "Insurance" }).await?;
    create!(BudgetPeriod::factory() {
        budget_id: yearly.id,
        start_date: date(2026, 1, 1),
        end_date: date(2026, 12, 31),
        allocated_amount: 100_000,
    })
    .await?;
    let monthly = create!(Budget::factory().monthly() { user_id: user.id, name: "Groceries" }).await?;
    create!(BudgetPeriod::factory() {
        budget_id: monthly.id,
        start_date: MONTH,
        end_date: MONTH.last_of_month(),
        allocated_amount: 50_000,
    })
    .await?;

    assert_eq!(build(&user).await?["budgets"]["total"], 1);

    Ok(())
}

#[laravel::test]
async fn the_summary_converts_investments_into_the_readers_currency(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let end = MONTH.last_of_month();
    create!(ExchangeRate {
        base_currency: "eur",
        date: end,
        rates: json!({ "usd": 2.0 })
    })
    .await?;
    let account =
        create!(Account::factory() { user_id: user.id, currency_code: "USD", r#type: AccountType::Investment }).await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: end,
        balance: 120_000_i64,
        invested_amount: Some(100_000_i64),
    })
    .await?;

    let invested = build(&user).await?["invested"].clone();

    assert_eq!(
        invested,
        json!({ "contributed": 50_000, "value": 60_000, "gain": 10_000, "currency": "EUR" })
    );

    Ok(())
}

#[laravel::test]
async fn the_summary_drops_an_archived_account_from_net_worth(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let end = MONTH.last_of_month();
    let open = checking(&user).await?;
    let archived = create!(Account::factory() {
        user_id: user.id,
        currency_code: "EUR",
        r#type: AccountType::Checking,
        archived_at: Some("2026-02-01T00:00:00Z".parse::<Timestamp>()?),
    })
    .await?;
    for account in [&open, &archived] {
        create!(AccountBalance::factory() { account_id: account.id, balance_date: end, balance: 500_000_i64 }).await?;
    }

    assert_eq!(build(&user).await?["net_worth"]["current"], 500_000);

    Ok(())
}

#[laravel::test]
async fn the_summary_leaves_an_emptied_account_out_of_investments(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let account =
        create!(Account::factory() { user_id: user.id, currency_code: "EUR", r#type: AccountType::Investment }).await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: MONTH,
        balance: 500_000_i64,
        invested_amount: Some(450_000_i64),
    })
    .await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: MONTH.saturating_add(10.days()),
        balance: 0_i64,
        invested_amount: None::<i64>,
    })
    .await?;

    assert!(build(&user).await?["invested"].is_null());

    Ok(())
}

/// `CardPickerTest`'s base payload with `overrides` merged in, as `array_replace_recursive` does.
fn payload(overrides: Value) -> Value {
    let mut base = json!({
        "has_history": true,
        "streak_months": 0,
        "best_savings_rate_in_year": false,
        "cashflow": { "income": 300_000, "savings_rate": 12.0 },
        "categories": { "total": 200_000, "count": 8, "top_share": 60.0 },
        "net_worth": { "current": 1_000_000, "year_percent": 2.0, "history": [{ "month": "2025-08", "value": 900_000 }] },
        "goal": null,
    });
    merge(&mut base, overrides);
    base
}

fn merge(base: &mut Value, overrides: Value) {
    match (base, overrides) {
        (Value::Object(base), Value::Object(overrides)) => {
            for (key, value) in overrides {
                match base.get_mut(&key) {
                    Some(existing) if existing.is_object() && value.is_object() => merge(existing, value),
                    _ => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, overrides) => *base = overrides,
    }
}

#[test]
fn the_picker_takes_the_first_card_whose_rule_holds() {
    let cases = [
        (json!({ "streak_months": 3 }), None, MonthlySummaryCard::Streak),
        (json!({ "streak_months": 2 }), None, MonthlySummaryCard::SpendingSplit),
        (
            json!({ "best_savings_rate_in_year": true }),
            None,
            MonthlySummaryCard::SavingsRate,
        ),
        (
            json!({ "goal": { "name": "Japan", "percent": 62.0 } }),
            Some(58.0),
            MonthlySummaryCard::SavingsGoal,
        ),
        (
            json!({ "goal": { "name": "Japan", "percent": 62.0 } }),
            Some(61.0),
            MonthlySummaryCard::SpendingSplit,
        ),
        (
            json!({ "goal": { "name": "Japan", "percent": 100.0 } }),
            None,
            MonthlySummaryCard::SavingsGoal,
        ),
        (
            json!({ "net_worth": { "current": 1_000_000, "year_percent": 18.4 } }),
            None,
            MonthlySummaryCard::NetWorth,
        ),
        (json!({}), None, MonthlySummaryCard::SpendingSplit),
    ];

    for (overrides, previous, expected) in cases {
        assert_eq!(
            card_picker::pick(&payload(overrides.clone()), previous),
            Some(expected),
            "{overrides}"
        );
    }
}

#[test]
fn the_picker_offers_no_card_when_nothing_moved() {
    let payload = payload(json!({
        "cashflow": { "income": 0, "savings_rate": 0.0 },
        "categories": { "total": 0, "count": 0, "top_share": 0.0 },
    }));

    assert_eq!(card_picker::pick(&payload, None), None);
}

#[test]
fn the_picker_offers_a_first_month_only_cards_it_can_draw() {
    let payload = payload(json!({
        "has_history": false,
        "streak_months": 5,
        "net_worth": { "current": 1_000_000, "year_percent": 40.0 },
    }));

    assert_eq!(
        card_picker::pick(&payload, None),
        Some(MonthlySummaryCard::SpendingSplit)
    );
}

#[test]
fn the_picker_lists_the_rest_as_alternatives() {
    let payload = payload(json!({ "streak_months": 4, "goal": { "name": "Japan", "percent": 62.0 } }));
    let chosen = card_picker::pick(&payload, None);

    let alternatives = card_picker::alternatives(&payload, chosen);

    assert!(!alternatives.contains(&chosen.unwrap()));
    assert!(alternatives.contains(&MonthlySummaryCard::SpendingSplit));
    assert!(alternatives.contains(&MonthlySummaryCard::SavingsGoal));
}

#[test]
fn the_picker_leaves_out_alternatives_without_figures() {
    let payload = payload(json!({ "best_savings_rate_in_year": true }));

    let alternatives = card_picker::alternatives(&payload, Some(MonthlySummaryCard::SavingsRate));

    assert!(!alternatives.contains(&MonthlySummaryCard::SavingsGoal));
    assert!(!alternatives.contains(&MonthlySummaryCard::Streak));
}

#[test]
fn the_picker_will_not_celebrate_a_year_from_nearly_nothing() {
    let payload = payload(json!({
        "net_worth": { "current": 125_944, "year_percent": 4848.7, "history": [{ "month": "2025-08", "value": 2545 }] },
    }));

    assert_eq!(
        card_picker::pick(&payload, None),
        Some(MonthlySummaryCard::SpendingSplit)
    );
}

#[laravel::test]
async fn the_summary_lists_connections_about_to_expire(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;
    let now = laravel::now().timestamp();
    for (bank, hours) in [("Soon", 5 * 24 + 3), ("Later", 30 * 24), ("Gone", -2)] {
        create!(BankingConnection::factory() {
            user_id: user.id,
            aspsp_name: bank,
            valid_until: Some(now.saturating_add((hours as i64).hours()).unwrap()),
        })
        .await?;
    }

    let connections = build(&user).await?["todos"]["expiring_connections"].clone();

    assert_eq!(connections, json!([{ "bank": "Soon", "days": 5 }]));

    Ok(())
}

#[laravel::test]
async fn last_months_goal_percent_is_read_only_for_the_same_goal(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let mut user = reader().await?;
    let space = user.active_space().await?;
    create!(MonthlySummary::factory() {
        user_id: user.id,
        space_id: space.id,
        period: "2026-01",
        payload: json!({ "goal": { "name": "Japan", "percent": 58 } }),
    })
    .await?;

    assert_eq!(
        builder::previous_goal_percent(&user, MONTH, Some("Japan")).await?,
        Some(58.0)
    );
    assert_eq!(builder::previous_goal_percent(&user, MONTH, Some("Car")).await?, None);
    assert_eq!(builder::previous_goal_percent(&user, MONTH, None).await?, None);
    assert_eq!(
        builder::previous_goal_percent(&user, MONTH.saturating_add(1.month()), Some("Japan")).await?,
        None
    );

    Ok(())
}

#[laravel::test]
async fn an_empty_month_reports_zeros_rather_than_dividing_by_nothing(app: Application) -> laravel::Result<()> {
    closed_march_tenth(&app);
    let user = reader().await?;

    let payload = build(&user).await?;

    assert_eq!(payload["cashflow"]["savings_rate"], json!(0));
    assert_eq!(payload["cashflow"]["expense_change_percent"], json!(0));
    assert_eq!(payload["streak_months"], json!(0));
    assert_eq!(payload["categories"]["top"], json!([]));
    assert_eq!(payload["biggest_drop"], Value::Null);
    assert_eq!(payload["account_names"], json!([]));
    assert_eq!(payload["has_history"], json!(false));

    Ok(())
}

/// Opens and closes the goal's months up to today, as the hourly command does.
async fn advance(goal: &mut SavingsGoal) -> laravel::Result<()> {
    goal.load(SavingsGoal::user).await?;
    periods::advance(&mut Targets::default(), goal).await?;

    Ok(())
}

async fn save(goal: &SavingsGoal, savings: &Account, amount: i64, day: Date) -> laravel::Result<()> {
    let transaction = create!(Transaction::factory() {
        user_id: savings.user_id,
        account_id: savings.id,
        currency_code: "EUR",
        amount,
        transaction_date: day,
    })
    .await?;

    transaction.attach_labels(goal.label_id).await
}

/// The two goals of `MonthlySavingsGoalSurfacesTest.php`: one met September, the other fell short.
#[laravel::test]
async fn the_summary_judges_each_monthly_goal_against_that_month(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-08-10T00:00:00Z".parse::<Timestamp>()?);
    let user = reader().await?;
    let savings =
        create!(Account::factory() { user_id: user.id, currency_code: "EUR", r#type: AccountType::Savings }).await?;
    let mut fund =
        create!(SavingsGoal::factory().monthly(30_000).recycle(&user) { user_id: user.id, name: "Emergency fund" })
            .await?;
    let mut trip =
        create!(SavingsGoal::factory().monthly(20_000).recycle(&user) { user_id: user.id, name: "Japan trip" }).await?;
    advance(&mut fund).await?;
    advance(&mut trip).await?;
    save(&fund, &savings, 30_000, date(2026, 8, 12)).await?;
    save(&fund, &savings, 32_000, date(2026, 9, 12)).await?;
    save(&trip, &savings, 15_000, date(2026, 9, 12)).await?;
    app.travel_to("2026-10-03T00:00:00Z".parse::<Timestamp>()?);
    advance(&mut fund).await?;
    advance(&mut trip).await?;

    let payload = builder::build(&user, date(2026, 9, 1), true).await?;

    assert_eq!(
        payload["monthly_goals"],
        json!({
            "total": 2,
            "met": 1,
            "saved": 47_000,
            "target": 50_000,
            "goals": [
                { "name": "Emergency fund", "saved": 32_000, "target": 30_000, "difference": 2_000, "met": true, "streak": 2 },
                { "name": "Japan trip", "saved": 15_000, "target": 20_000, "difference": -5_000, "met": false, "streak": 0 },
            ],
        })
    );

    Ok(())
}

#[laravel::test]
async fn the_summary_has_no_monthly_goals_section_without_monthly_goals(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-03T00:00:00Z".parse::<Timestamp>()?);
    let user = reader().await?;
    create!(SavingsGoal::factory().recycle(&user) { user_id: user.id }).await?;

    let payload = builder::build(&user, date(2026, 9, 1), true).await?;

    assert_eq!(payload.get("monthly_goals"), Some(&Value::Null));

    Ok(())
}
