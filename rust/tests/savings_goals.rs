//! `App\Models\SavingsGoal`'s saved amount, the savings goal services and the monthly stats, ported
//! from the in-process tests of `tests/Feature/SavingsGoalTest.php`, `MonthlySavingsGoalTest.php`
//! and `SavingsGoalOwnerTimezoneTest.php`.

use app::enums::{AccountType, CategoryType, MonthlyTargetType, SavingsGoalKind, SavingsGoalMonthStatus};
use app::models::{Account, Category, ExchangeRate, SavingsGoal, SavingsGoalPeriod, Space, Transaction, User};
use app::services::savings_goals::periods::{self, Targets};
use app::services::savings_goals::{self, GoalChanges, MonthlyTarget, NewGoal, monthly};
use laravel::http::client;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

async fn savings_user() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", timezone: "UTC" }).await
}

/// The contribution sign depends on the account type, so every test spells it out.
async fn account(user: &User, r#type: AccountType) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type, currency_code: "EUR" }).await
}

async fn goal(user: &User, target_amount: i64, initial_amount: i64) -> laravel::Result<SavingsGoal> {
    create!(SavingsGoal::factory().recycle(user) { user_id: user.id, target_amount, initial_amount }).await
}

/// A transaction of `amount` on `account`, tagged with the goal's label.
async fn tagged(goal: &SavingsGoal, account: &Account, amount: i64) -> laravel::Result<Transaction> {
    let transaction = create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        currency_code: "EUR",
        amount,
    })
    .await?;
    transaction.attach_labels(goal.label_id).await?;

    Ok(transaction)
}

#[laravel::test]
async fn savings_goal_saved_amount_is_the_negated_net_flow_outside_a_savings_account(
    _app: Application,
) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = goal(&user, 500_000, 0).await?;
    let checking = account(&user, AccountType::Checking).await?;
    tagged(&goal, &checking, -50_000).await?;
    tagged(&goal, &checking, 20_000).await?;

    assert_eq!(goal.saved_amount_in_cents().await?, 30_000);

    Ok(())
}

#[laravel::test]
async fn savings_goal_saved_amount_counts_a_savings_account_inflow(_app: Application) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = goal(&user, 500_000, 0).await?;
    let savings = account(&user, AccountType::Savings).await?;
    tagged(&goal, &savings, 50_000).await?;
    tagged(&goal, &savings, -20_000).await?;

    assert_eq!(goal.saved_amount_in_cents().await?, 30_000);

    Ok(())
}

#[laravel::test]
async fn savings_goal_each_leg_of_a_transfer_counts_on_its_own_terms(_app: Application) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = goal(&user, 500_000, 0).await?;
    tagged(&goal, &account(&user, AccountType::Checking).await?, -50_000).await?;
    tagged(&goal, &account(&user, AccountType::Savings).await?, 50_000).await?;

    assert_eq!(goal.saved_amount_in_cents().await?, 100_000);

    Ok(())
}

#[laravel::test]
async fn savings_goal_list_applies_the_same_sign_rule_per_account_type(_app: Application) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = goal(&user, 400_000, 0).await?;
    tagged(&goal, &account(&user, AccountType::Checking).await?, -50_000).await?;
    tagged(&goal, &account(&user, AccountType::Savings).await?, 30_000).await?;
    tagged(&goal, &account(&user, AccountType::Savings).await?, -10_000).await?;

    let listed = SavingsGoal::with_stats(std::slice::from_ref(&goal)).await?;

    assert_eq!(listed[0]["stats"]["saved"], 70_000);
    assert_eq!(goal.saved_amount_in_cents().await?, 70_000);

    Ok(())
}

#[laravel::test]
async fn savings_goal_starting_amount_adds_to_the_tagged_transactions(_app: Application) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = goal(&user, 500_000, 100_000).await?;
    tagged(&goal, &account(&user, AccountType::Checking).await?, -25_000).await?;

    assert_eq!(goal.saved_amount_in_cents().await?, 125_000);

    Ok(())
}

#[laravel::test]
async fn savings_goal_list_adds_the_starting_amount_to_its_progress(_app: Application) -> laravel::Result<()> {
    let user = savings_user().await?;
    let goal = goal(&user, 400_000, 100_000).await?;
    tagged(&goal, &account(&user, AccountType::Checking).await?, -100_000).await?;

    let listed = SavingsGoal::with_stats(std::slice::from_ref(&goal)).await?;

    assert_eq!(listed[0]["initial_amount"], 100_000);
    assert_eq!(listed[0]["stats"]["saved"], 200_000);
    assert_eq!(listed[0]["stats"]["percentage"], 50.0);

    Ok(())
}

#[laravel::test]
async fn monthly_goal_opening_the_same_month_twice_returns_the_existing_period(
    _app: Application,
) -> laravel::Result<()> {
    let user = savings_user().await?;
    let mut goal = SavingsGoal::factory().monthly(30_000).recycle(&user).create().await?;
    goal.load(SavingsGoal::user).await?;
    let mut targets = Targets::default();

    let first = periods::open_period(&mut targets, &goal, date(2026, 10, 20)).await?;
    let second = periods::open_period(&mut targets, &goal, date(2026, 10, 1)).await?;

    assert_eq!(second.id, first.id);
    let count = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
        .count()
        .await?;
    assert_eq!(count, 1);

    Ok(())
}

fn monthly_goal(name: &str, kind: MonthlyTargetType, amount: Option<i64>, rate: Option<Decimal>) -> NewGoal {
    NewGoal {
        name: name.to_owned(),
        kind: SavingsGoalKind::Monthly,
        target_amount: 0,
        initial_amount: 0,
        target_date: None,
        monthly_target: Some(MonthlyTarget { kind, amount, rate }),
        notify_on_month_end_reminder: Some(true),
        auto_tag_account: None,
        count_current_balance: false,
    }
}

#[laravel::test]
async fn monthly_goal_in_a_shared_space_measures_income_against_every_member(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-03T00:00:00Z".parse::<Timestamp>()?);
    let user = savings_user().await?;
    let partner = savings_user().await?;
    let household = create!(Space::factory() { owner_id: user.id }).await?;
    household.add_member(&partner, "member").await?;

    for (member, amount) in [(&user, 200_000), (&partner, 100_000)] {
        let checking = create!(Account::factory() {
            user_id: member.id,
            space_id: household.id,
            r#type: AccountType::Checking,
            currency_code: "EUR",
        })
        .await?;
        let salary = create!(Category::factory() {
            user_id: member.id,
            space_id: household.id,
            r#type: CategoryType::Income,
        })
        .await?;
        create!(Transaction::factory() {
            user_id: member.id,
            account_id: checking.id,
            category_id: salary.id,
            amount,
            currency_code: "EUR",
            transaction_date: date(2026, 9, 20),
        })
        .await?;
    }

    let goal = savings_goals::create_from_input(
        &user,
        &household,
        monthly_goal(
            "Household fund",
            MonthlyTargetType::IncomeRate,
            None,
            Some("10".parse()?),
        ),
    )
    .await?;

    let period = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
        .sole()
        .await?;
    assert_eq!(period.income_base, Some(300_000));
    assert_eq!(period.resolved_target_amount, Some(30_000));

    Ok(())
}

/// A monthly goal of a user in `timezone`, created on `created_at` with its months up to then open.
async fn timezone_goal(app: &Application, timezone: Option<&str>) -> laravel::Result<SavingsGoal> {
    app.travel_to("2026-10-05T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR", timezone }).await?;
    let mut goal = SavingsGoal::factory().monthly(30_000).recycle(&user).create().await?;
    goal.load(SavingsGoal::user).await?;
    periods::advance(&mut Targets::default(), &goal).await?;

    Ok(goal)
}

#[laravel::test]
async fn monthly_goal_month_in_progress_is_the_owners_month(app: Application) -> laravel::Result<()> {
    let cases = [
        (
            Some("America/Argentina/Buenos_Aires"),
            "2026-11-01T00:30:00Z",
            "2026-10",
            1,
        ),
        (Some("UTC"), "2026-11-01T00:30:00Z", "2026-11", 30),
        (Some("Asia/Tokyo"), "2026-10-31T16:00:00Z", "2026-11", 30),
        (Some("UTC"), "2026-10-31T16:00:00Z", "2026-10", 1),
        (None, "2026-11-01T00:30:00Z", "2026-11", 30),
    ];
    for (timezone, now, expected, days_left) in cases {
        let goal = timezone_goal(&app, timezone).await?;
        app.travel_to(now.parse::<Timestamp>()?);

        let stats = monthly::for_goal(&goal).await?;
        let current = stats.current.expect("a running goal has a month in progress");

        assert_eq!(current.entry.month, expected, "{timezone:?} at {now}");
        assert_eq!(current.days_left, days_left, "{timezone:?} at {now}");
    }

    Ok(())
}

#[laravel::test]
async fn monthly_goal_keeps_october_unjudged_until_it_is_over_for_the_owner(app: Application) -> laravel::Result<()> {
    let goal = timezone_goal(&app, Some("America/Argentina/Buenos_Aires")).await?;
    app.travel_to("2026-11-01T00:30:00Z".parse::<Timestamp>()?);

    let history = monthly::for_goal(&goal).await?.history;

    let months: Vec<&str> = history.iter().map(|entry| entry.month.as_str()).collect();
    assert_eq!(months, ["2026-10"]);
    assert_eq!(history[0].status, SavingsGoalMonthStatus::InProgress);

    Ok(())
}

#[laravel::test]
async fn monthly_goal_created_on_the_owners_last_evening_opens_that_month_as_partial(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-01T01:00:00Z".parse::<Timestamp>()?);
    let mut user = create!(User::factory().onboarded() { timezone: "America/Argentina/Buenos_Aires" }).await?;
    let space = user.active_space().await?;

    let goal = savings_goals::create_from_input(
        &user,
        &space,
        monthly_goal("Emergency fund", MonthlyTargetType::Amount, Some(30_000), None),
    )
    .await?;

    let months: Vec<Date> = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
        .pluck(SavingsGoalPeriod::month)
        .await?;
    assert_eq!(months, [date(2026, 10, 1)]);
    assert_eq!(goal.created_month(), date(2026, 10, 1));
    assert!(goal.is_partial_month(date(2026, 10, 1)));

    app.travel_to("2026-11-01T04:00:00Z".parse::<Timestamp>()?);
    let mut fresh = SavingsGoal::find(goal.id).await?.unwrap();
    fresh.load(SavingsGoal::user).await?;
    let history = monthly::for_goal(&fresh).await?.history;

    let months: Vec<&str> = history.iter().map(|entry| entry.month.as_str()).collect();
    assert_eq!(months, ["2026-10", "2026-11"]);
    assert_eq!(history[0].status, SavingsGoalMonthStatus::Partial);

    Ok(())
}

/// A target as the fixture spells it.
fn fixture_target(target: &Value) -> laravel::Result<MonthlyTarget> {
    let kind = if target["type"] == "income_rate" {
        MonthlyTargetType::IncomeRate
    } else {
        MonthlyTargetType::Amount
    };
    let rate = match target["rate"].as_str() {
        Some(rate) => Some(rate.parse()?),
        None => None,
    };

    Ok(MonthlyTarget {
        kind,
        amount: target["amount"].as_i64(),
        rate,
    })
}

fn moment(value: &Value) -> laravel::Result<Timestamp> {
    Ok(value.as_str().unwrap_or_default().parse()?)
}

/// Plays out each scenario `fixtures/monthly-savings-by-php.php` played in PHP: the same goal, the
/// same transactions and the same things happening to it at the same moments, then compares the
/// months stored and the stats.
#[laravel::test]
async fn monthly_savings_goals_match_the_ones_php_plays_out(app: Application) -> laravel::Result<()> {
    let _http = client::fake().prevent_stray_requests();
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/monthly-savings-by-php.json"))?;

    for (index, scenario) in scenarios.iter().enumerate() {
        ExchangeRate::query().delete().await?;
        for rates in scenario["rates"].as_array().into_iter().flatten() {
            let day: Date = rates["date"].as_str().unwrap_or_default().parse()?;
            for base in ["eur", "usd"] {
                create!(ExchangeRate::factory() { base_currency: base, date: day, rates: rates[base].clone() }).await?;
            }
        }

        let created = moment(&scenario["created"])?;
        app.travel_to(created);
        let mut user = create!(User::factory().onboarded() {
            currency_code: scenario["currency"].as_str().unwrap_or_default(),
            timezone: scenario["timezone"].as_str(),
        })
        .await?;
        let space = user.active_space().await?;
        let mut accounts = Vec::new();
        for account in scenario["accounts"].as_array().into_iter().flatten() {
            let r#type = if account["type"] == "savings" {
                AccountType::Savings
            } else {
                AccountType::Checking
            };
            accounts.push(
                create!(Account::factory() {
                    user_id: user.id,
                    space_id: space.id,
                    r#type,
                    currency_code: account["currency"].as_str().unwrap_or_default(),
                })
                .await?,
            );
        }
        let income =
            create!(Category::factory() { user_id: user.id, space_id: space.id, r#type: CategoryType::Income }).await?;
        let expense =
            create!(Category::factory() { user_id: user.id, space_id: space.id, r#type: CategoryType::Expense })
                .await?;
        let mut tagged = Vec::new();
        for row in scenario["transactions"].as_array().into_iter().flatten() {
            let account = &accounts[usize::try_from(row["account"].as_u64().unwrap_or_default())?];
            let category_id = match row["category"].as_str() {
                Some("income") => Some(income.id),
                Some(_) => Some(expense.id),
                None => None,
            };
            let transaction = create!(Transaction::factory() {
                user_id: user.id,
                space_id: space.id,
                account_id: account.id,
                category_id,
                currency_code: account.currency_code.as_str(),
                amount: row["amount"].as_i64().unwrap_or_default(),
                transaction_date: row["date"].as_str().unwrap_or_default().parse::<Date>()?,
                deleted_at: row["deleted"].as_bool().unwrap_or_default().then_some(created),
            })
            .await?;
            if row["tagged"] == true {
                tagged.push(transaction);
            }
        }

        let mut new_goal = monthly_goal(&format!("Goal {index}"), MonthlyTargetType::Amount, None, None);
        new_goal.monthly_target = Some(fixture_target(&scenario["target"])?);
        let goal = savings_goals::create_from_input(&user, &space, new_goal).await?;
        for transaction in &tagged {
            transaction.attach_labels(goal.label_id).await?;
        }

        for action in scenario["actions"].as_array().into_iter().flatten() {
            app.travel_to(moment(&action["at"])?);
            let mut goal = SavingsGoal::find(goal.id).await?.unwrap();
            goal.load(SavingsGoal::user).await?;
            match action["op"].as_str() {
                Some("advance") => {
                    periods::advance(&mut Targets::default(), &goal).await?;
                }
                Some("edit") => {
                    let changes = GoalChanges {
                        monthly_target: Some(fixture_target(&action["target"])?),
                        ..GoalChanges::default()
                    };
                    savings_goals::update(&mut goal, changes).await?;
                }
                _ => savings_goals::archive(&mut goal).await?,
            }
        }

        app.travel_to(moment(&scenario["now"])?);
        let mut goal = SavingsGoal::find(goal.id).await?.unwrap();
        goal.load(SavingsGoal::user).await?;
        let stored: Vec<Value> = SavingsGoalPeriod::query()
            .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
            .order_by(SavingsGoalPeriod::month)
            .get()
            .await?
            .iter()
            .map(|period| {
                json!({
                    "month": period.month.to_string(),
                    "target_type": period.target_type,
                    "target_amount": period.target_amount,
                    "resolved_target_amount": period.resolved_target_amount,
                    "income_base": period.income_base,
                    "closed": period.closed_at.is_some(),
                })
            })
            .collect();

        assert_eq!(
            stored,
            scenario["expected"]["periods"].as_array().cloned().unwrap_or_default(),
            "periods of scenario {index}"
        );
        assert_eq!(
            serde_json::to_value(monthly::for_goal(&goal).await?)?,
            scenario["expected"]["monthly"],
            "stats of scenario {index}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn dashboard_sends_the_running_monthly_goals(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-10T09:00:00Z".parse::<Timestamp>()?);
    let user = savings_user().await?;
    let mut goal = SavingsGoal::factory().monthly(30_000).recycle(&user).create().await?;
    goal.load(SavingsGoal::user).await?;
    periods::advance(&mut Targets::default(), &goal).await?;

    app.get("/dashboard")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .load_deferred_props()
        .await
        .satisfies("monthlySavingsGoals", |goals: Vec<Value>| {
            goals.len() == 1 && goals[0]["monthly"]["current"]["target"] == 30_000
        })
        .satisfies("monthlySavingsLastMonth", |last: Value| last.is_null());

    Ok(())
}
