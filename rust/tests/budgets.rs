//! `App\Models\Budget`, its periods and their budget transactions, and `App\Models\SavingsGoal`.

use app::enums::{BudgetExpenseType, BudgetPeriodType, LabelSource, RolloverType, SavingsGoalMonthStatus};
use app::models::{
    Budget, BudgetPeriod, BudgetTransaction, PaceStatus, SavingsGoal, SavingsGoalPeriod, Transaction, User,
};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

fn day(value: &str) -> Date {
    value.parse().unwrap()
}

/// A monthly carry-over budget of a user in `timezone`, with October and November 2026 periods.
async fn october_and_november_budget(timezone: Option<&str>) -> laravel::Result<Budget> {
    let user = create!(User::factory() { timezone }).await?;
    let budget = create!(Budget::factory() {
        user_id: user.id,
        period_type: BudgetPeriodType::Monthly,
        period_start_day: Some(1),
        rollover_type: RolloverType::CarryOver,
    })
    .await?;

    for (start_date, end_date) in [
        (date(2026, 10, 1), date(2026, 10, 31)),
        (date(2026, 11, 1), date(2026, 11, 30)),
    ] {
        create!(BudgetPeriod::factory() {
            budget_id: budget.id,
            start_date,
            end_date,
            allocated_amount: 10_000,
        })
        .await?;
    }

    Ok(budget)
}

#[laravel::test]
async fn budgets_current_period_is_the_one_covering_the_owners_today(app: Application) -> laravel::Result<()> {
    for (timezone, now, expected_start) in [
        (
            Some("America/Argentina/Buenos_Aires"),
            "2026-11-01T00:30:00Z",
            "2026-10-01",
        ),
        (Some("UTC"), "2026-11-01T00:30:00Z", "2026-11-01"),
        (None, "2026-11-01T00:30:00Z", "2026-11-01"),
        (Some("Asia/Tokyo"), "2026-10-31T16:00:00Z", "2026-11-01"),
        (Some("UTC"), "2026-10-31T16:00:00Z", "2026-10-01"),
    ] {
        app.travel_to(now.parse::<Timestamp>()?);
        let mut budget = october_and_november_budget(timezone).await?;

        let current = budget.current_period().await?.unwrap();
        assert_eq!(current.start_date, day(expected_start), "{timezone:?} at {now}");

        let mut budgets = Budget::query().filter(Budget::id.eq(budget.id)).get().await?;
        Budget::load_current_periods(&mut budgets).await?;
        assert_eq!(
            budgets[0].current_periods[0].start_date,
            day(expected_start),
            "{timezone:?} at {now}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn budgets_current_periods_are_eager_loaded_per_owner(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-01T00:30:00Z".parse::<Timestamp>()?);
    let buenos_aires = october_and_november_budget(Some("America/Argentina/Buenos_Aires")).await?;
    let utc = october_and_november_budget(Some("UTC")).await?;

    let mut budgets = Budget::query().with(Budget::user).get().await?;
    // One owner already loaded, the other read by the loader.
    budgets[1] = Budget::find(budgets[1].id).await?.unwrap();
    Budget::load_current_periods(&mut budgets).await?;

    let starts_of = |id| -> Vec<Date> {
        let budget = budgets.iter().find(|budget| budget.id == id).unwrap();
        budget.current_periods.iter().map(|period| period.start_date).collect()
    };
    assert_eq!(starts_of(buenos_aires.id), [date(2026, 10, 1)]);
    assert_eq!(starts_of(utc.id), [date(2026, 11, 1)]);

    Ok(())
}

#[laravel::test]
async fn budgets_current_period_is_found_on_its_boundary_days(app: Application) -> laravel::Result<()> {
    for now in ["2026-01-31T15:30:00Z", "2026-01-01T23:59:59Z"] {
        app.travel_to(now.parse::<Timestamp>()?);
        let mut budget = Budget::factory().monthly().create().await?;
        create!(BudgetPeriod::factory() {
            budget_id: budget.id,
            start_date: date(2026, 1, 1),
            end_date: date(2026, 1, 31),
            allocated_amount: 100_000,
        })
        .await?;

        let current = budget.current_period().await?.unwrap();
        assert_eq!(
            (current.start_date, current.end_date),
            (date(2026, 1, 1), date(2026, 1, 31)),
            "{now}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn budgets_current_period_is_the_latest_start_when_two_cover_today(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-08-20T09:00:00Z".parse::<Timestamp>()?);
    let mut budget = create!(Budget::factory() {
        period_type: BudgetPeriodType::Biweekly,
        period_start_day: Some(0),
    })
    .await?;
    let spurious = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 8, 9),
        end_date: date(2026, 8, 22),
        allocated_amount: 10_000,
    })
    .await?;
    let on_grid = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 8, 16),
        end_date: date(2026, 8, 29),
        allocated_amount: 10_000,
    })
    .await?;

    let current = budget.current_period().await?.unwrap();
    assert_eq!(current.id, on_grid.id);
    assert_ne!(current.id, spurious.id);

    // The chain continues from the latest start, inclusive of a period starting on its end date.
    let following = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 8, 29),
        end_date: date(2026, 9, 11),
    })
    .await?;
    assert_eq!(budget.period_following(&on_grid).await?.unwrap().id, following.id);
    assert!(budget.period_following(&following).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn budget_periods_spend_and_remaining_come_from_their_budget_transactions(
    _app: Application,
) -> laravel::Result<()> {
    let period = create!(BudgetPeriod::factory() { allocated_amount: 50_000, carried_over_amount: 9_000 }).await?;
    assert_eq!(period.spent_amount().await?, 0);

    for amount in [12_000, 3_000] {
        let transaction = Transaction::factory().create().await?;
        create!(BudgetTransaction::factory() {
            transaction_id: transaction.id,
            budget_period_id: period.id,
            amount,
        })
        .await?;
    }

    assert_eq!(period.spent_amount().await?, 15_000);
    // The carried-over amount stays out of what is left.
    assert_eq!(period.remaining_amount().await?, 35_000);

    let mut transaction = Transaction::query().first().await?.unwrap();
    transaction.load(Transaction::budget_transactions).await?;
    assert_eq!(transaction.budget_transactions.len(), 1);

    Ok(())
}

#[laravel::test]
async fn budgets_serialize_without_their_owner_or_internal_columns(_app: Application) -> laravel::Result<()> {
    let mut budget = Budget::factory().fixed().create().await?;
    budget.load((Budget::user, Budget::periods)).await?;

    assert_eq!(budget.expense_type, BudgetExpenseType::Fixed);
    assert!(budget.space_id.is_some(), "filled from the owner's current space");

    let json = serde_json::to_value(&budget)?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "user_id",
            "name",
            "position",
            "period_type",
            "period_start_day",
            "is_catch_all",
            "archived_at",
            "rollover_type",
            "expense_type",
            "created_at",
            "updated_at",
            "deleted_at",
            "notify_on_new_transaction",
            "notify_on_close_to_limit",
            "notify_on_over_limit",
            "periods",
        ]
    );
    assert_eq!(json["rollover_type"], "carry_over");
    assert_eq!(json["is_catch_all"], false);

    let period = BudgetPeriod::factory().create().await?;
    let json = serde_json::to_value(&period)?;
    assert!(json["start_date"].as_str().unwrap().len() == 10, "a bare Y-m-d date");

    Ok(())
}

#[laravel::test]
async fn budget_period_types_accept_their_own_start_days(_app: Application) -> laravel::Result<()> {
    assert_eq!(BudgetPeriodType::Weekly.start_day_range(), 0..=6);
    assert_eq!(BudgetPeriodType::Monthly.start_day_range(), 1..=31);
    assert_eq!(BudgetPeriodType::Biweekly.label(), "Bi-weekly");
    assert_eq!(RolloverType::Reset.label(), "Reset/Pool");

    Ok(())
}

#[test]
fn savings_goal_starting_amount_does_not_inflate_the_projected_pace() {
    let stats = SavingsGoal::project(
        300_000,
        1_000_000,
        date(2026, 6, 20),
        Some(date(2026, 12, 31)),
        date(2026, 7, 30),
        300_000,
    );

    assert_eq!(stats.rate_per_day, 0.0);
    assert_eq!(stats.estimated_date, None);
    let expected_today = stats.expected_today.unwrap();
    assert!(expected_today > 300_000 && expected_today < 450_000, "{expected_today}");
    assert_eq!(stats.status, Some(PaceStatus::Behind));
}

#[test]
fn savings_goal_projection_reports_behind_schedule_and_a_required_monthly_pace() {
    let stats = SavingsGoal::project(
        100_000,
        500_000,
        date(2026, 6, 20),
        Some(date(2026, 9, 18)),
        date(2026, 7, 20),
        0,
    );

    assert_eq!(stats.status, Some(PaceStatus::Behind));
    assert_eq!(stats.percentage, 20.0);
    assert_eq!(stats.required_per_month, Some(200_000));
    assert!(stats.estimated_date.is_some());
}

#[test]
fn savings_goal_projection_reports_a_completed_goal() {
    let stats = SavingsGoal::project(
        520_000,
        500_000,
        date(2026, 6, 20),
        Some(date(2026, 9, 18)),
        date(2026, 7, 20),
        0,
    );

    assert_eq!(stats.status, Some(PaceStatus::Completed));
    assert_eq!(stats.required_per_month, Some(0));
}

#[test]
fn savings_goal_effective_start_anchors_on_the_earliest_contribution_predating_creation() {
    let created: Timestamp = "2026-07-20T00:00:00Z".parse().unwrap();

    let start = SavingsGoal::effective_start(created, Some(date(2024, 7, 20)));
    assert_eq!(start, date(2024, 7, 20));

    let stats = SavingsGoal::project(250_000, 500_000, start, None, date(2026, 7, 20), 0);
    assert!(stats.rate_per_day < 1000.0);
}

#[test]
fn savings_goal_effective_start_keeps_the_creation_date_without_an_earlier_contribution() {
    let created: Timestamp = "2026-07-20T00:00:00Z".parse().unwrap();

    assert_eq!(SavingsGoal::effective_start(created, None), date(2026, 7, 20));
    assert_eq!(
        SavingsGoal::effective_start(created, Some(date(2026, 8, 1))),
        date(2026, 7, 20)
    );
}

#[test]
fn savings_goal_nothing_is_late_during_the_first_month() {
    let start = date(2026, 11, 2);
    let target = Some(date(2027, 7, 31));
    let status = |saved, today| SavingsGoal::project(saved, 500_000, start, target, today, 0).status;

    assert_eq!(status(0, date(2026, 11, 3)), Some(PaceStatus::Starting));
    assert_eq!(status(100, date(2026, 11, 29)), Some(PaceStatus::Starting));
    assert_eq!(status(200_000, date(2026, 11, 29)), Some(PaceStatus::Ahead));
    assert_eq!(status(0, date(2026, 12, 2)), Some(PaceStatus::Behind));
}

#[test]
fn savings_goal_target_inside_the_first_month_gets_its_verdict_right_away() {
    let stats = SavingsGoal::project(
        0,
        500_000,
        date(2026, 11, 2),
        Some(date(2026, 11, 20)),
        date(2026, 11, 10),
        0,
    );

    assert_eq!(stats.status, Some(PaceStatus::Behind));
}

#[test]
fn savings_goal_with_money_added_on_pace_during_its_first_month_reads_on_track() {
    let stats = SavingsGoal::project(
        37_000,
        500_000,
        date(2026, 11, 1),
        Some(date(2027, 7, 31)),
        date(2026, 11, 21),
        0,
    );

    assert_eq!(stats.status, Some(PaceStatus::OnTrack));
    assert_eq!(stats.first_check, Some(date(2026, 11, 30)));

    let json = serde_json::to_value(&stats).unwrap();
    assert_eq!(json["status"], "on_track");
    assert_eq!(json["first_check"], "2026-11-30");
}

#[laravel::test]
async fn savings_goals_months_are_the_owners(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-01T01:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { timezone: "America/Argentina/Buenos_Aires" }).await?;
    let mut goal = SavingsGoal::factory().monthly(30_000).recycle(&user).create().await?;
    goal.load(SavingsGoal::user).await?;

    // Still 31 October for the owner: a goal created in the month's last days, as a partial one.
    assert_eq!(goal.owner_today(), date(2026, 10, 31));
    assert_eq!(goal.created_month(), date(2026, 10, 1));
    assert!(goal.is_partial_month(date(2026, 10, 1)));
    assert!(!goal.is_partial_month(date(2026, 11, 1)));
    assert!(SavingsGoalMonthStatus::Met.is_judged());
    assert!(!SavingsGoalMonthStatus::Partial.is_judged());

    Ok(())
}

#[laravel::test]
async fn savings_goals_save_under_a_label_of_their_own(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let mut goal = SavingsGoal::factory().recycle(&user).create().await?;
    goal.load(SavingsGoal::label).await?;

    let label = goal.label.as_ref().unwrap();
    assert_eq!(label.user_id, user.id);
    assert_eq!(label.name, goal.name);
    assert_eq!(label.source, LabelSource::SavingsGoal);

    let json = serde_json::to_value(&goal)?;
    assert!(json.get("space_id").is_none() && json.get("auto_tag_rule_id").is_none());
    assert_eq!(json["kind"], "one_off");

    let archived = SavingsGoal::factory().archived(12_345).recycle(&user).create().await?;
    assert_eq!(archived.archived_saved_amount, Some(12_345));
    let mut archived = SavingsGoal::find(archived.id).await?.unwrap();
    archived.load(SavingsGoal::label).await?;
    assert!(archived.label.is_none(), "archiving deletes the label");

    let period = SavingsGoalPeriod::factory().create().await?;
    assert_eq!(period.month_key(), laravel::now().date().strftime("%Y-%m").to_string());

    Ok(())
}

#[laravel::test]
async fn savings_goals_auto_tagging_an_account_are_the_running_ones(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(app::models::Account::factory() { user_id: user.id }).await?;
    let goal = create!(SavingsGoal::factory() { auto_tag_account_id: Some(account.id) })
        .recycle(&user)
        .await?;
    create!(SavingsGoal::factory().archived(0) { auto_tag_account_id: Some(account.id) })
        .recycle(&user)
        .await?;

    let running = SavingsGoal::auto_tagging_account(account.id, None).await?;
    assert_eq!(running.map(|found| found.id), Some(goal.id));
    assert!(
        SavingsGoal::auto_tagging_account(account.id, Some(&goal))
            .await?
            .is_none()
    );

    Ok(())
}

#[test]
fn savings_goal_projection_rounds_half_away_from_zero() {
    // 23 over 40 days is 0.575 a day, a hair below in binary: PHP 8.4+ still rounds it up.
    let stats = SavingsGoal::project(23, 500_000, date(2026, 6, 1), None, date(2026, 7, 11), 0);
    assert_eq!(stats.rate_per_day, 0.58);

    // 9 of 2000 is 0.44999999999999996 %: PHP rounds the float it has, down.
    let stats = SavingsGoal::project(9, 2_000, date(2026, 6, 1), None, date(2026, 7, 11), 0);
    assert_eq!(stats.percentage, 0.4);
}

#[test]
fn savings_goal_too_slow_to_reach_its_target_has_no_estimated_date() {
    let stats = SavingsGoal::project(1, 100_000_000_000, date(2026, 6, 1), None, date(2026, 9, 9), 0);

    assert_eq!(stats.estimated_date, None);
}
