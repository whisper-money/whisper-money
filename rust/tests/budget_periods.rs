//! `App\Services\BudgetPeriodService` and the `budgets:generate-periods` command
//! (`BudgetPeriodServiceTest.php`, `GenerateBudgetPeriodsCommandTest.php`).

use app::enums::{BudgetPeriodType, RolloverType};
use app::models::{Budget, BudgetPeriod, BudgetTransaction, User};
use app::services::budget_periods::{close_period, generate_period, generate_previous_period, period_dates};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};

fn day(value: &str) -> Date {
    value.parse().unwrap()
}

fn at(app: &Application, today: &str) {
    app.travel_to(format!("{today}T09:00:00Z").parse::<Timestamp>().unwrap());
}

async fn budget(period_type: BudgetPeriodType, start_day: i32, rollover_type: RolloverType) -> laravel::Result<Budget> {
    budget_of(
        &User::factory().onboarded().create().await?,
        period_type,
        start_day,
        rollover_type,
    )
    .await
}

async fn budget_of(
    user: &User,
    period_type: BudgetPeriodType,
    start_day: i32,
    rollover_type: RolloverType,
) -> laravel::Result<Budget> {
    create!(Budget::factory() {
        user_id: user.id,
        period_type,
        period_start_day: Some(start_day),
        rollover_type,
    })
    .await
}

async fn period(budget: &Budget, start: &str, end: &str) -> laravel::Result<BudgetPeriod> {
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: day(start),
        end_date: day(end),
        allocated_amount: 10_000_i64,
    })
    .await
}

async fn spend(period: &BudgetPeriod, amount: i64) -> laravel::Result<()> {
    create!(BudgetTransaction::factory() { budget_period_id: period.id, amount }).await?;

    Ok(())
}

async fn fresh(period: &BudgetPeriod) -> laravel::Result<BudgetPeriod> {
    BudgetPeriod::query()
        .filter(BudgetPeriod::id.eq(period.id))
        .first_or_fail()
        .await
}

async fn windows(budget: &Budget) -> laravel::Result<Vec<(Date, Date)>> {
    Ok(budget
        .periods()
        .order_by(BudgetPeriod::start_date)
        .get()
        .await?
        .into_iter()
        .map(|period| (period.start_date, period.end_date))
        .collect())
}

#[laravel::test]
async fn generating_a_period_opens_the_window_after_the_latest_or_the_current_one(
    app: Application,
) -> laravel::Result<()> {
    let cases = [
        (
            "2026-06-02",
            BudgetPeriodType::Monthly,
            Some(("2026-05-01", "2026-05-31")),
            "2026-06-01",
            "2026-06-30",
        ),
        (
            "2026-05-12",
            BudgetPeriodType::Weekly,
            Some(("2026-05-04", "2026-05-10")),
            "2026-05-11",
            "2026-05-17",
        ),
        (
            "2026-06-02",
            BudgetPeriodType::Yearly,
            Some(("2025-01-01", "2025-12-31")),
            "2026-01-01",
            "2026-12-31",
        ),
        (
            "2026-05-15",
            BudgetPeriodType::Monthly,
            None,
            "2026-05-01",
            "2026-05-31",
        ),
        ("2026-05-15", BudgetPeriodType::Yearly, None, "2026-01-01", "2026-12-31"),
    ];

    for (today, period_type, latest, start, end) in cases {
        at(&app, today);
        let mut budget = budget(period_type, 1, RolloverType::Reset).await?;
        if let Some((latest_start, latest_end)) = latest {
            period(&budget, latest_start, latest_end).await?;
        }

        let generated = generate_period(&mut budget, None, None, false).await?;

        assert_eq!(
            (generated.start_date, generated.end_date),
            (day(start), day(end)),
            "{today} {period_type:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn generating_a_period_that_exists_hands_back_the_existing_one(app: Application) -> laravel::Result<()> {
    at(&app, "2026-06-15");
    let mut budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::Reset).await?;
    let existing = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: day("2026-06-01"),
        end_date: day("2026-06-30"),
        allocated_amount: 44_500_i64,
    })
    .await?;

    let generated = generate_period(&mut budget, Some(100), Some(day("2026-06-15")), false).await?;

    assert_eq!(generated.id, existing.id);
    assert_eq!(generated.allocated_amount, 44_500);
    assert_eq!(budget.periods().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn quarterly_windows_follow_the_calendar_quarter(_app: Application) -> laravel::Result<()> {
    let quarterly = Budget {
        period_type: BudgetPeriodType::Quarterly,
        period_start_day: Some(15),
        ..budget(BudgetPeriodType::Quarterly, 15, RolloverType::Reset).await?
    };

    for (reference, start, end) in [
        ("2026-02-14", "2026-01-01", "2026-03-31"),
        ("2028-03-31", "2028-01-01", "2028-03-31"),
        ("2026-04-01", "2026-04-01", "2026-06-30"),
        ("2026-08-31", "2026-07-01", "2026-09-30"),
        ("2026-12-31", "2026-10-01", "2026-12-31"),
    ] {
        assert_eq!(
            period_dates(&quarterly, day(reference)),
            (day(start), day(end)),
            "{reference}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn quarterly_periods_advance_across_the_year_boundary(app: Application) -> laravel::Result<()> {
    at(&app, "2027-01-02");
    let mut budget = budget(BudgetPeriodType::Quarterly, 1, RolloverType::Reset).await?;
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: day("2026-10-01"),
        end_date: day("2026-12-31"),
        allocated_amount: 30_000_i64,
    })
    .await?;

    let next = generate_period(&mut budget, None, None, false).await?;

    assert_eq!((next.start_date, next.end_date), (date(2027, 1, 1), date(2027, 3, 31)));
    assert_eq!(next.allocated_amount, 30_000);

    Ok(())
}

#[laravel::test]
async fn quarterly_periods_chain_back_without_gaps(app: Application) -> laravel::Result<()> {
    at(&app, "2026-05-15");
    let mut budget = budget(BudgetPeriodType::Quarterly, 1, RolloverType::Reset).await?;
    let mut current = generate_period(&mut budget, Some(30_000), Some(day("2026-05-15")), false).await?;

    for _ in 0..3 {
        current = generate_previous_period(&mut budget, &current, None, false).await?;
    }

    assert_eq!(
        windows(&budget).await?,
        [
            (day("2025-07-01"), day("2025-09-30")),
            (day("2025-10-01"), day("2025-12-31")),
            (day("2026-01-01"), day("2026-03-31")),
            (day("2026-04-01"), day("2026-06-30")),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_previous_period_meets_the_current_one(app: Application) -> laravel::Result<()> {
    let cases = [
        (BudgetPeriodType::Biweekly, 0, "2026-08-20", "2026-08-02", "2026-08-15"),
        (BudgetPeriodType::Weekly, 0, "2026-08-20", "2026-08-09", "2026-08-15"),
        (BudgetPeriodType::Monthly, 1, "2026-03-15", "2026-02-01", "2026-02-28"),
        (BudgetPeriodType::Monthly, 1, "2026-05-15", "2026-04-01", "2026-04-30"),
        (BudgetPeriodType::Monthly, 1, "2026-01-15", "2025-12-01", "2025-12-31"),
        (BudgetPeriodType::Yearly, 1, "2026-08-20", "2025-01-01", "2025-12-31"),
        (BudgetPeriodType::Quarterly, 1, "2026-08-20", "2026-04-01", "2026-06-30"),
        (BudgetPeriodType::Quarterly, 1, "2026-02-10", "2025-10-01", "2025-12-31"),
    ];

    for (period_type, start_day, today, start, end) in cases {
        at(&app, today);
        let mut budget = budget(period_type, start_day, RolloverType::Reset).await?;
        let current = generate_period(&mut budget, Some(10_000), Some(day(today)), false).await?;

        let previous = generate_previous_period(&mut budget, &current, None, false).await?;

        assert_eq!(
            (previous.start_date, previous.end_date),
            (day(start), day(end)),
            "{period_type:?} {today}"
        );
        assert_eq!(previous.end_date.tomorrow()?, current.start_date);
    }

    Ok(())
}

#[laravel::test]
async fn the_previous_period_of_a_budget_anchored_past_the_28th_does_not_overlap(
    app: Application,
) -> laravel::Result<()> {
    at(&app, "2026-03-29");
    let mut budget = budget(BudgetPeriodType::Monthly, 29, RolloverType::Reset).await?;
    let current = generate_period(&mut budget, Some(10_000), Some(day("2026-03-29")), false).await?;

    let previous = generate_previous_period(&mut budget, &current, None, false).await?;

    assert_eq!(current.start_date, day("2026-03-29"));
    assert_eq!(
        (previous.start_date, previous.end_date),
        (day("2026-02-01"), day("2026-02-28"))
    );

    Ok(())
}

#[laravel::test]
async fn closing_a_quarter_carries_its_leftover_into_the_next(app: Application) -> laravel::Result<()> {
    at(&app, "2026-04-02");
    let mut budget = budget(BudgetPeriodType::Quarterly, 1, RolloverType::CarryOver).await?;
    let first = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: day("2026-01-01"),
        end_date: day("2026-03-31"),
        allocated_amount: 30_000_i64,
    })
    .await?;
    spend(&first, 12_000).await?;

    close_period(&mut budget, &first).await?;

    let second = budget
        .periods()
        .filter(BudgetPeriod::start_date.eq(day("2026-04-01")))
        .first_or_fail()
        .await?;
    assert_eq!(second.end_date, day("2026-06-30"));
    assert_eq!(second.carried_over_amount, 18_000);

    Ok(())
}

#[laravel::test]
async fn closing_carries_into_the_period_that_already_follows(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    let july = period(&budget, "2026-07-01", "2026-07-31").await?;
    let august = period(&budget, "2026-08-01", "2026-08-31").await?;
    let september = period(&budget, "2026-09-01", "2026-09-30").await?;
    spend(&july, 4_000).await?;

    close_period(&mut budget, &july).await?;
    close_period(&mut budget, &july).await?;

    assert_eq!(fresh(&august).await?.carried_over_amount, 6_000);
    assert_eq!(fresh(&september).await?.carried_over_amount, 0);
    assert_eq!(budget.periods().count().await?, 3);

    Ok(())
}

#[laravel::test]
async fn closing_never_carries_into_another_budget(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget_a = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    let july = period(&budget_a, "2026-07-01", "2026-07-31").await?;
    let other = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    let someone_elses = period(&other, "2026-08-01", "2026-08-31").await?;
    spend(&july, 4_000).await?;

    close_period(&mut budget_a, &july).await?;

    assert_eq!(fresh(&someone_elses).await?.carried_over_amount, 0);
    assert_eq!(
        windows(&budget_a).await?,
        [
            (day("2026-07-01"), day("2026-07-31")),
            (day("2026-08-01"), day("2026-08-31"))
        ]
    );
    assert_eq!(
        budget_a
            .periods()
            .filter(BudgetPeriod::start_date.eq(day("2026-08-01")))
            .first_or_fail()
            .await?
            .carried_over_amount,
        6_000
    );

    Ok(())
}

#[laravel::test]
async fn closing_a_resetting_budget_carries_nothing(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::Reset).await?;
    let july = period(&budget, "2026-07-01", "2026-07-31").await?;
    let mut august = period(&budget, "2026-08-01", "2026-08-31").await?;
    update!(august {
        carried_over_amount: 500_i64
    })
    .await?;

    close_period(&mut budget, &july).await?;

    assert_eq!(fresh(&august).await?.carried_over_amount, 0);

    Ok(())
}

#[laravel::test]
async fn closing_finds_a_successor_starting_on_the_closed_period_last_day(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget = budget(BudgetPeriodType::Monthly, 0, RolloverType::CarryOver).await?;
    let ended = period(&budget, "2026-06-30", "2026-07-30").await?;
    let current = period(&budget, "2026-07-30", "2026-08-30").await?;
    spend(&ended, 4_000).await?;

    close_period(&mut budget, &ended).await?;

    assert_eq!(fresh(&current).await?.carried_over_amount, 6_000);
    assert_eq!(fresh(&ended).await?.carried_over_amount, 0);
    assert_eq!(budget.periods().count().await?, 2);

    Ok(())
}

async fn generate_periods(app: &Application) {
    app.command("budgets:generate-periods").await.assert_successful();
}

#[laravel::test]
async fn the_command_keeps_the_chain_two_periods_ahead_however_often_it_runs(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    for (start, end) in [
        ("2026-05-01", "2026-05-31"),
        ("2026-06-01", "2026-06-30"),
        ("2026-07-01", "2026-07-31"),
        ("2026-08-01", "2026-08-31"),
    ] {
        period(&budget, start, end).await?;
    }

    for _ in 0..3 {
        generate_periods(&app).await;
    }

    let windows = windows(&budget).await?;
    assert_eq!(windows.len(), 6);
    assert_eq!(windows.last().unwrap().1, day("2026-10-31"));

    Ok(())
}

#[laravel::test]
async fn the_command_leaves_the_current_period_alone(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    period(&budget, "2026-07-01", "2026-07-31").await?;
    period(&budget, "2026-08-01", "2026-08-31").await?;

    generate_periods(&app).await;

    let current = budget.current_period().await?.expect("a current period");
    assert_eq!(
        (current.start_date, current.end_date),
        (day("2026-08-01"), day("2026-08-31"))
    );
    assert_eq!(current.allocated_amount, 10_000);

    Ok(())
}

#[laravel::test]
async fn the_command_restarts_a_long_dead_chain_on_today(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    period(&budget, "2026-02-01", "2026-02-28").await?;

    generate_periods(&app).await;

    let current = budget.current_period().await?.expect("a current period");
    assert_eq!(current.start_date, day("2026-08-01"));

    Ok(())
}

#[laravel::test]
async fn the_command_skips_archived_budgets(app: Application) -> laravel::Result<()> {
    at(&app, "2026-03-15");
    let mut budget = budget(BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await?;
    period(&budget, "2026-01-01", "2026-01-31").await?;
    update!(budget {
        archived_at: Some(laravel::now().timestamp())
    })
    .await?;

    generate_periods(&app).await;

    assert_eq!(budget.periods().count().await?, 1);

    Ok(())
}

fn moment(app: &Application, instant: &str) {
    app.travel_to(instant.parse::<Timestamp>().unwrap());
}

/// A monthly budget that carries over, of an owner in `timezone`.
async fn budget_in(timezone: Option<&str>) -> laravel::Result<Budget> {
    let user = create!(User::factory().onboarded() { timezone }).await?;

    budget_of(&user, BudgetPeriodType::Monthly, 1, RolloverType::CarryOver).await
}

async fn october_and_november_budget(timezone: Option<&str>) -> laravel::Result<Budget> {
    let budget = budget_in(timezone).await?;
    period(&budget, "2026-10-01", "2026-10-31").await?;
    period(&budget, "2026-11-01", "2026-11-30").await?;

    Ok(budget)
}

#[laravel::test]
async fn a_new_budget_starts_on_the_owners_today(app: Application) -> laravel::Result<()> {
    moment(&app, "2026-11-01T00:30:00Z");
    let mut budget = budget_in(Some("America/Argentina/Buenos_Aires")).await?;

    let period = generate_period(&mut budget, None, None, false).await?;

    assert_eq!(period.start_date, date(2026, 10, 1));

    Ok(())
}

#[laravel::test]
async fn the_command_closes_a_period_once_it_is_over_for_the_owner(app: Application) -> laravel::Result<()> {
    let buenos_aires = Some("America/Argentina/Buenos_Aires");
    let cases = [
        (buenos_aires, "2026-11-01T00:30:00Z", false),
        (buenos_aires, "2026-11-01T03:30:00Z", true),
        (Some("UTC"), "2026-11-01T00:30:00Z", true),
        (None, "2026-11-01T00:30:00Z", true),
        (Some("Asia/Tokyo"), "2026-10-31T16:00:00Z", true),
        (Some("UTC"), "2026-10-31T16:00:00Z", false),
    ];
    for (timezone, now, october_closed) in cases {
        moment(&app, now);
        let budget = october_and_november_budget(timezone).await?;

        generate_periods(&app).await;

        let november = budget
            .periods()
            .filter(BudgetPeriod::start_date.eq(date(2026, 11, 1)))
            .first_or_fail()
            .await?;
        // Nothing was spent in October, so closing it carries the whole 10,000 over.
        assert_eq!(
            november.carried_over_amount,
            if october_closed { 10_000 } else { 0 },
            "{timezone:?} at {now}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn the_command_keeps_the_chain_ahead_of_the_owners_today(app: Application) -> laravel::Result<()> {
    // Already 1 November in Tokyo: December and January are the two periods ahead.
    moment(&app, "2026-10-31T16:00:00Z");
    let budget = october_and_november_budget(Some("Asia/Tokyo")).await?;

    generate_periods(&app).await;
    generate_periods(&app).await;

    let starts: Vec<Date> = windows(&budget).await?.into_iter().map(|(start, _)| start).collect();
    assert_eq!(
        starts,
        [
            date(2026, 10, 1),
            date(2026, 11, 1),
            date(2026, 12, 1),
            date(2027, 1, 1)
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_monthly_budget_whose_start_day_is_0_always_has_a_period_covering_today(
    app: Application,
) -> laravel::Result<()> {
    for today in ["2026-08-31", "2026-03-29", "2026-03-31", "2026-08-20"] {
        at(&app, today);
        let budget = budget(BudgetPeriodType::Monthly, 0, RolloverType::Reset).await?;

        let (start, end) = period_dates(&budget, day(today));

        assert!(start <= day(today) && end >= day(today), "{today}: {start}..{end}");
    }

    Ok(())
}

#[laravel::test]
async fn a_monthly_budget_starts_on_the_day_it_was_given(_app: Application) -> laravel::Result<()> {
    let budget = budget(BudgetPeriodType::Monthly, 15, RolloverType::Reset).await?;

    assert_eq!(
        period_dates(&budget, day("2026-08-20")),
        (day("2026-08-15"), day("2026-09-14"))
    );

    Ok(())
}

#[laravel::test]
async fn a_weekly_budget_starts_on_sunday_when_its_start_day_is_0(_app: Application) -> laravel::Result<()> {
    let budget = budget(BudgetPeriodType::Weekly, 0, RolloverType::Reset).await?;

    assert_eq!(
        period_dates(&budget, day("2026-08-20")),
        (day("2026-08-16"), day("2026-08-22"))
    );

    Ok(())
}

#[laravel::test]
async fn the_command_gets_a_frozen_day_0_budget_moving_again(app: Application) -> laravel::Result<()> {
    at(&app, "2026-08-20");
    let mut budget = budget(BudgetPeriodType::Monthly, 0, RolloverType::Reset).await?;
    period(&budget, "2026-05-31", "2026-06-30").await?;
    period(&budget, "2026-06-30", "2026-07-29").await?;

    generate_periods(&app).await;

    assert!(budget.current_period().await?.is_some());

    Ok(())
}
