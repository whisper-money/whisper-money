//! `App\Services\CreditCards\StatementSchedule`, ported from
//! `tests/Unit/Services/CreditCards/StatementScheduleTest.php`.

use app::enums::StatementFrequency::{self, Monthly, Weekly};
use app::services::credit_cards::{StatementCycle, StatementSchedule};
use laravel::time::civil::Date;

fn d(day: &str) -> Date {
    day.parse().expect("a Y-m-d date")
}

fn schedule(closing: &str, due: &str, frequency: StatementFrequency) -> StatementSchedule {
    StatementSchedule::new(d(closing), d(due), frequency)
}

fn cycle(from: &str, closing: &str, due: &str) -> StatementCycle {
    StatementCycle {
        period_from: d(from),
        closing_date: d(closing),
        due_date: d(due),
    }
}

#[test]
fn it_picks_the_statement_charged_next() {
    let cases = [
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-03",
            ("2026-02-06", "2026-03-05", "2026-03-20"),
            false,
        ),
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-10",
            ("2026-02-06", "2026-03-05", "2026-03-20"),
            true,
        ),
        (
            "2026-01-31",
            "2026-02-05",
            "2026-02-03",
            ("2026-01-01", "2026-01-31", "2026-02-05"),
            true,
        ),
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-05",
            ("2026-02-06", "2026-03-05", "2026-03-20"),
            false,
        ),
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-20",
            ("2026-02-06", "2026-03-05", "2026-03-20"),
            true,
        ),
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-21",
            ("2026-03-06", "2026-04-05", "2026-04-20"),
            false,
        ),
        (
            "2020-01-15",
            "2020-02-05",
            "2026-07-01",
            ("2026-05-16", "2026-06-15", "2026-07-05"),
            true,
        ),
        (
            "2026-09-01",
            "2026-10-11",
            "2026-10-02",
            ("2026-08-02", "2026-09-01", "2026-10-11"),
            true,
        ),
        (
            "2026-09-01",
            "2026-10-11",
            "2026-10-12",
            ("2026-09-02", "2026-10-01", "2026-11-11"),
            true,
        ),
        (
            "2030-01-15",
            "2030-02-05",
            "2026-07-01",
            ("2026-05-16", "2026-06-15", "2026-07-05"),
            true,
        ),
    ];

    for (closing, due, today, (from, expected_closing, expected_due), is_final) in cases {
        let next = schedule(closing, due, Monthly).next_payment_on(d(today));

        assert_eq!(
            next.cycle,
            cycle(from, expected_closing, expected_due),
            "{closing} {due} {today}"
        );
        assert_eq!(next.is_final, is_final, "{closing} {due} {today}");
    }
}

#[test]
fn it_reports_the_cycle_still_collecting_purchases() {
    let cases = [
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-03",
            ("2026-02-06", "2026-03-05", "2026-03-20"),
        ),
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-05",
            ("2026-02-06", "2026-03-05", "2026-03-20"),
        ),
        (
            "2026-03-05",
            "2026-03-20",
            "2026-03-06",
            ("2026-03-06", "2026-04-05", "2026-04-20"),
        ),
        (
            "2020-01-15",
            "2020-02-05",
            "2026-07-01",
            ("2026-06-16", "2026-07-15", "2026-08-05"),
        ),
    ];

    for (closing, due, today, (from, expected_closing, expected_due)) in cases {
        assert_eq!(
            schedule(closing, due, Monthly).open_cycle_on(d(today)),
            cycle(from, expected_closing, expected_due),
            "{today}"
        );
    }
}

#[test]
fn it_keeps_a_closing_on_the_31st_on_the_last_day_of_short_months_without_drifting() {
    let cases = [
        (1, "2027-02-28"),
        (2, "2027-03-31"),
        (3, "2027-04-30"),
        (4, "2027-05-31"),
        (13, "2028-02-29"),
        (14, "2028-03-31"),
        (-2, "2026-11-30"),
    ];

    for (offset, expected) in cases {
        assert_eq!(
            schedule("2027-01-31", "2027-02-10", Monthly).cycle(offset).closing_date,
            d(expected),
            "{offset}"
        );
    }
}

#[test]
fn it_starts_each_period_the_day_after_the_previous_closing() {
    assert_eq!(
        schedule("2027-01-31", "2027-02-10", Monthly).cycle(2),
        cycle("2027-03-01", "2027-03-31", "2027-04-10")
    );
}

#[test]
fn it_counts_both_ends_of_the_period_as_part_of_the_cycle() {
    let cycle = schedule("2026-03-05", "2026-03-20", Monthly).cycle(0);

    assert!(cycle.contains(d("2026-02-06")));
    assert!(cycle.contains(d("2026-03-05")));
    assert!(!cycle.contains(d("2026-02-05")));
    assert!(!cycle.contains(d("2026-03-06")));
}

// 2026-10-01 is a Thursday: the statement closes every Thursday and is charged the Monday after.

#[test]
fn it_reports_the_weekly_cycle_still_collecting_purchases() {
    let cases = [
        (
            "2026-10-01",
            "2026-10-05",
            "2026-09-29",
            ("2026-09-25", "2026-10-01", "2026-10-05"),
        ),
        (
            "2026-10-01",
            "2026-10-05",
            "2026-10-01",
            ("2026-09-25", "2026-10-01", "2026-10-05"),
        ),
        (
            "2026-10-01",
            "2026-10-05",
            "2026-10-02",
            ("2026-10-02", "2026-10-08", "2026-10-12"),
        ),
        (
            "2020-01-02",
            "2020-01-06",
            "2026-10-13",
            ("2026-10-09", "2026-10-15", "2026-10-19"),
        ),
        (
            "2030-01-03",
            "2030-01-07",
            "2026-10-13",
            ("2026-10-09", "2026-10-15", "2026-10-19"),
        ),
    ];

    for (closing, due, today, (from, expected_closing, expected_due)) in cases {
        assert_eq!(
            schedule(closing, due, Weekly).open_cycle_on(d(today)),
            cycle(from, expected_closing, expected_due),
            "{closing} {today}"
        );
    }
}

#[test]
fn it_picks_the_weekly_statement_charged_next() {
    let cases = [
        ("2026-10-05", "2026-10-03", "2026-10-01", "2026-10-05", true),
        ("2026-10-05", "2026-10-05", "2026-10-01", "2026-10-05", true),
        ("2026-10-05", "2026-10-06", "2026-10-08", "2026-10-12", false),
        ("2026-10-08", "2026-10-08", "2026-10-01", "2026-10-08", true),
        ("2026-10-08", "2026-10-09", "2026-10-08", "2026-10-15", true),
    ];

    for (due, today, expected_closing, expected_due, is_final) in cases {
        let next = schedule("2026-10-01", due, Weekly).next_payment_on(d(today));

        assert_eq!(next.cycle.closing_date, d(expected_closing), "{due} {today}");
        assert_eq!(next.cycle.due_date, d(expected_due), "{due} {today}");
        assert_eq!(next.is_final, is_final, "{due} {today}");
    }
}

#[test]
fn it_moves_weekly_cycles_a_week_at_a_time_from_the_anchor() {
    let weekly = schedule("2026-10-01", "2026-10-05", Weekly);

    assert_eq!(weekly.cycle(0), cycle("2026-09-25", "2026-10-01", "2026-10-05"));
    assert_eq!(weekly.cycle(5), cycle("2026-10-30", "2026-11-05", "2026-11-09"));
    assert_eq!(weekly.cycle(-1), cycle("2026-09-18", "2026-09-24", "2026-09-28"));
}

// 2026-10-15 is a Thursday: the statement closes every Thursday and is charged that same day.

#[test]
fn it_picks_the_statement_charged_the_day_it_closes() {
    let cases = [
        (Weekly, "2026-10-13", "2026-10-15", false),
        (Weekly, "2026-10-15", "2026-10-15", false),
        (Weekly, "2026-10-16", "2026-10-22", false),
        (Monthly, "2026-10-15", "2026-10-15", false),
        (Monthly, "2026-10-16", "2026-11-15", false),
    ];

    for (frequency, today, expected, is_final) in cases {
        let next = schedule("2026-10-15", "2026-10-15", frequency).next_payment_on(d(today));

        assert_eq!(next.cycle.closing_date, d(expected), "{frequency:?} {today}");
        assert_eq!(next.cycle.due_date, d(expected), "{frequency:?} {today}");
        assert_eq!(next.is_final, is_final, "{frequency:?} {today}");
    }
}

#[test]
fn it_reports_the_statement_a_payment_made_on_a_day_pays() {
    let cases = [
        ("2026-10-15", "2026-10-15", Weekly, "2026-10-15", "2026-10-15"),
        ("2026-10-15", "2026-10-15", Weekly, "2026-10-14", "2026-10-08"),
        ("2026-10-15", "2026-10-15", Weekly, "2026-10-16", "2026-10-15"),
        ("2026-10-15", "2026-10-15", Monthly, "2026-10-15", "2026-10-15"),
        ("2026-10-01", "2026-10-05", Weekly, "2026-10-01", "2026-09-24"),
        ("2026-10-01", "2026-10-05", Weekly, "2026-10-03", "2026-10-01"),
        ("2026-03-05", "2026-03-20", Monthly, "2026-03-05", "2026-02-05"),
    ];

    for (closing, due, frequency, day, expected) in cases {
        assert_eq!(
            schedule(closing, due, frequency).statement_paid_on(d(day)).closing_date,
            d(expected),
            "{closing} {due} {day}"
        );
    }
}
