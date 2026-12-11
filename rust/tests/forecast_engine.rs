//! The forecast engine (`App\Services\Forecast`): the calendar, `OccurrenceExpander`,
//! `ForecastProjector`, `ForecastAlertEvaluator` and `BalanceTrendFitter`, checked case by case
//! and against what PHP's engine works out for the shared client fixtures and random scenarios.

use std::collections::BTreeMap;

use app::enums::{AccountType, ForecastAlertLevel, ForecastEstimateKind, ForecastFrequency};
use app::services::forecast::alerts::{self, AlertSummary};
use app::services::forecast::calendar::{add_months, horizon_end};
use app::services::forecast::occurrences::{ExpandableItem, ItemOverride, ItemVersion, Occurrence, expand};
use app::services::forecast::projector::{
    MonthlyEstimate, ProjectedMonth, Projection, ProjectionAccount, ProjectionInput, project,
};
use app::services::forecast::trend::{BalanceTrend, fit};
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

#[test]
fn forecast_calendar_adds_months_clamped_to_a_short_month() {
    for (anchor, months, expected) in [
        ("2027-01-31", 1, "2027-02-28"),
        ("2027-01-31", 2, "2027-03-31"),
        ("2024-02-29", 12, "2025-02-28"),
        ("2024-02-29", 48, "2028-02-29"),
        ("2027-11-15", 3, "2028-02-15"),
    ] {
        assert_eq!(add_months(day(anchor), months), day(expected), "{anchor} + {months}");
    }
}

#[test]
fn forecast_calendar_ends_a_horizon_on_its_last_months_last_day() {
    assert_eq!(horizon_end(date(2027, 4, 17), 1), date(2027, 4, 30));
    assert_eq!(horizon_end(date(2027, 11, 2), 4), date(2028, 2, 29));
}

fn item(frequency: ForecastFrequency, anchor: &str) -> ExpandableItem {
    ExpandableItem {
        id: "item".to_owned(),
        account_id: "account".to_owned(),
        destination_account_id: None,
        frequency,
        anchor_date: day(anchor),
        ends_on: None,
        versions: vec![version(anchor, -1000)],
        overrides: Vec::new(),
    }
}

fn version(effective_from: &str, amount: i64) -> ItemVersion {
    ItemVersion {
        effective_from: day(effective_from),
        amount,
    }
}

fn expanded(item: &ExpandableItem, from: &str, to: &str) -> Vec<(String, i64)> {
    expand([item], day(from), day(to))
        .into_iter()
        .map(|occurrence| (occurrence.date.to_string(), occurrence.amount))
        .collect()
}

fn dates(item: &ExpandableItem, from: &str, to: &str) -> Vec<String> {
    expanded(item, from, to).into_iter().map(|(date, _)| date).collect()
}

#[test]
fn occurrence_expander_repeats_a_line_every_period_from_its_anchor() {
    let monthly: Vec<String> = (1..=12).map(|month| format!("2027-{month:02}-15")).collect();
    for (frequency, expected) in [
        (ForecastFrequency::Monthly, monthly),
        (
            ForecastFrequency::Bimonthly,
            ["01", "03", "05", "07", "09", "11"]
                .map(|month| format!("2027-{month}-15"))
                .to_vec(),
        ),
        (
            ForecastFrequency::Quarterly,
            ["01", "04", "07", "10"]
                .map(|month| format!("2027-{month}-15"))
                .to_vec(),
        ),
        (ForecastFrequency::Yearly, vec!["2027-01-15".to_owned()]),
        (ForecastFrequency::Once, vec!["2027-01-15".to_owned()]),
    ] {
        assert_eq!(
            dates(&item(frequency, "2027-01-15"), "2027-01-01", "2027-12-31"),
            expected,
            "{frequency:?}"
        );
    }
}

#[test]
fn occurrence_expander_clamps_an_anchor_on_the_31st_and_returns_to_it() {
    assert_eq!(
        dates(
            &item(ForecastFrequency::Monthly, "2027-01-31"),
            "2027-01-01",
            "2027-04-30"
        ),
        ["2027-01-31", "2027-02-28", "2027-03-31", "2027-04-30"]
    );
}

#[test]
fn occurrence_expander_keeps_the_schedule_of_a_line_anchored_before_the_range() {
    assert_eq!(
        dates(
            &item(ForecastFrequency::Bimonthly, "2026-12-10"),
            "2027-01-01",
            "2027-04-30"
        ),
        ["2027-02-10", "2027-04-10"]
    );
}

#[test]
fn occurrence_expander_stops_a_line_on_its_end_date() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-15");
    line.ends_on = Some(date(2027, 3, 15));

    assert_eq!(
        dates(&line, "2027-01-01", "2027-12-31"),
        ["2027-01-15", "2027-02-15", "2027-03-15"]
    );
}

#[test]
fn occurrence_expander_takes_the_amount_of_the_version_in_force() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-15");
    line.versions = vec![version("2027-03-01", -2000), version("2027-01-15", -1000)];

    assert_eq!(
        expanded(&line, "2027-01-01", "2027-04-30"),
        [
            ("2027-01-15".to_owned(), -1000),
            ("2027-02-15".to_owned(), -1000),
            ("2027-03-15".to_owned(), -2000),
            ("2027-04-15".to_owned(), -2000),
        ]
    );
}

#[test]
fn occurrence_expander_uses_the_first_version_before_it_starts() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-15");
    line.versions = vec![version("2027-03-01", -2000)];

    assert_eq!(
        expanded(&line, "2027-01-01", "2027-01-31"),
        [("2027-01-15".to_owned(), -2000)]
    );
}

#[test]
fn occurrence_expander_expands_nothing_for_a_line_without_an_amount() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-15");
    line.versions.clear();

    assert!(expanded(&line, "2027-01-01", "2027-12-31").is_empty());
}

#[test]
fn occurrence_expander_applies_an_override_that_changes_skips_or_moves() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-15");
    line.overrides = vec![
        ItemOverride {
            occurrence_date: date(2027, 2, 15),
            amount: Some(-5000),
            ..ItemOverride::default()
        },
        ItemOverride {
            occurrence_date: date(2027, 3, 15),
            skipped: true,
            ..ItemOverride::default()
        },
        ItemOverride {
            occurrence_date: date(2027, 4, 15),
            moved_to: Some(date(2027, 4, 2)),
            ..ItemOverride::default()
        },
    ];

    let occurrences: Vec<_> = expand([&line], date(2027, 1, 1), date(2027, 4, 30))
        .into_iter()
        .map(|occurrence| (occurrence.date, occurrence.occurrence_date, occurrence.amount))
        .collect();

    assert_eq!(
        occurrences,
        [
            (date(2027, 1, 15), date(2027, 1, 15), -1000),
            (date(2027, 2, 15), date(2027, 2, 15), -5000),
            (date(2027, 4, 2), date(2027, 4, 15), -1000),
        ]
    );
}

#[test]
fn occurrence_expander_brings_a_moved_occurrence_into_the_range_and_drops_one_moved_out() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-01");
    line.overrides = vec![
        ItemOverride {
            occurrence_date: date(2027, 2, 1),
            moved_to: Some(date(2027, 1, 30)),
            ..ItemOverride::default()
        },
        ItemOverride {
            occurrence_date: date(2027, 1, 1),
            moved_to: Some(date(2026, 12, 31)),
            ..ItemOverride::default()
        },
    ];

    assert_eq!(dates(&line, "2027-01-01", "2027-01-31"), ["2027-01-30"]);
}

#[test]
fn occurrence_expander_sorts_every_lines_occurrences_by_date() {
    let mut second = item(ForecastFrequency::Monthly, "2027-01-20");
    second.id = "b".to_owned();
    let mut first = item(ForecastFrequency::Monthly, "2027-01-05");
    first.id = "a".to_owned();

    let occurrences: Vec<String> = expand([&second, &first], date(2027, 1, 1), date(2027, 2, 28))
        .into_iter()
        .map(|occurrence| format!("{} {}", occurrence.date, occurrence.item_id))
        .collect();

    assert_eq!(
        occurrences,
        ["2027-01-05 a", "2027-01-20 b", "2027-02-05 a", "2027-02-20 b"]
    );
}

#[test]
fn occurrence_expander_carries_a_transfers_destination() {
    let mut line = item(ForecastFrequency::Monthly, "2027-01-01");
    line.destination_account_id = Some("savings".to_owned());

    let occurrence = &expand([&line], date(2027, 1, 1), date(2027, 1, 31))[0];

    assert_eq!(occurrence.destination_account_id.as_deref(), Some("savings"));
    assert!(occurrence.is_transfer());
}

fn account(id: &str, opening_balance: i64) -> ProjectionAccount {
    ProjectionAccount {
        id: id.to_owned(),
        opening_balance,
        ..ProjectionAccount::default()
    }
}

fn occurrence(date: &str, amount: i64, account: &str, destination: Option<&str>) -> Occurrence {
    Occurrence {
        item_id: "item".to_owned(),
        account_id: account.to_owned(),
        destination_account_id: destination.map(str::to_owned),
        date: day(date),
        occurrence_date: day(date),
        amount,
    }
}

fn projection(
    accounts: Vec<ProjectionAccount>,
    occurrences: Vec<Occurrence>,
    estimates: Vec<MonthlyEstimate>,
    start: &str,
    horizon_months: i32,
) -> Projection {
    project(&ProjectionInput {
        accounts,
        occurrences,
        estimates,
        start_date: day(start),
        horizon_months,
    })
}

fn first_month(
    accounts: Vec<ProjectionAccount>,
    occurrences: Vec<Occurrence>,
    estimates: Vec<MonthlyEstimate>,
) -> Value {
    let projection = projection(accounts, occurrences, estimates, "2027-04-01", 1);

    serde_json::to_value(&projection.accounts[0].months[0]).expect("a month")
}

/// The fields of `actual` that `expected` names, as Pest's `toMatchArray()` compares.
fn assert_matches(actual: &Value, expected: &Value) {
    for (key, value) in expected.as_object().expect("an object") {
        assert_eq!(&actual[key], value, "{key} in {actual}");
    }
}

#[test]
fn forecast_projector_reports_the_lowest_end_of_day_balance_not_the_close() {
    let month = first_month(
        vec![account("current", 100_000)],
        vec![
            occurrence("2027-04-01", -150_000, "current", None),
            occurrence("2027-04-28", 200_000, "current", None),
        ],
        Vec::new(),
    );

    assert_matches(
        &month,
        &json!({"month": "2027-04", "min": -50000, "minDate": "2027-04-01", "close": 150_000, "income": 200_000, "expenses": 150_000}),
    );
}

#[test]
fn forecast_projector_nets_a_days_flows_before_measuring_the_minimum() {
    let month = first_month(
        vec![account("current", 0)],
        vec![
            occurrence("2027-04-01", -1000, "current", None),
            occurrence("2027-04-01", 5000, "current", None),
        ],
        Vec::new(),
    );

    assert_eq!(month["min"], 4000);
}

#[test]
fn forecast_projector_spreads_the_estimated_spend_evenly() {
    let month = first_month(
        vec![account("current", 30000)],
        Vec::new(),
        vec![
            MonthlyEstimate::expense("current", "2027-04", 20000),
            MonthlyEstimate::expense("current", "2027-04", 10000),
        ],
    );

    assert_matches(
        &month,
        &json!({"close": 0, "min": 0, "estimated": 30000, "expenses": 30000, "band": 12000, "pessimisticMin": -12000}),
    );
}

#[test]
fn forecast_projector_spreads_the_start_months_estimate_over_the_days_left() {
    let result = projection(
        vec![account("current", 10000)],
        vec![occurrence("2027-04-30", 5000, "current", None)],
        vec![MonthlyEstimate::expense("current", "2027-04", 10000)],
        "2027-04-21",
        1,
    );

    assert_matches(
        &serde_json::to_value(&result.accounts[0].months[0]).expect("a month"),
        &json!({"min": 1000, "minDate": "2027-04-29", "close": 5000}),
    );
}

#[test]
fn forecast_projector_sizes_each_months_band_from_its_own_estimate() {
    let months = projection(
        vec![account("current", 0)],
        Vec::new(),
        vec![MonthlyEstimate::expense("current", "2027-04", 50000)],
        "2027-04-01",
        2,
    )
    .accounts
    .remove(0)
    .months;

    assert_eq!(months.iter().map(|month| month.band).collect::<Vec<_>>(), [20000, 0]);
    assert_eq!(months[1].pessimistic_min, -50000);
}

#[test]
fn forecast_projector_moves_a_transfer_between_both_accounts() {
    let result = projection(
        vec![account("current", 100_000), account("savings", 0)],
        vec![occurrence("2027-04-01", -40000, "current", Some("savings"))],
        Vec::new(),
        "2027-04-01",
        1,
    );
    let month = |index: usize| serde_json::to_value(&result.accounts[index].months[0]).expect("a month");

    assert_matches(&month(0), &json!({"close": 60000, "transfers": -40000, "expenses": 0}));
    assert_matches(&month(1), &json!({"close": 40000, "transfers": 40000, "income": 0}));
    assert_matches(
        &serde_json::to_value(&result.total[0]).expect("a month"),
        &json!({"close": 100_000, "min": 100_000, "transfers": 0, "income": 0, "expenses": 0}),
    );
}

#[test]
fn forecast_projector_takes_the_total_minimum_from_the_summed_balances() {
    let result = projection(
        vec![account("a", 0), account("b", 0)],
        vec![
            occurrence("2027-04-05", -1000, "a", None),
            occurrence("2027-04-05", 1000, "a", None),
            occurrence("2027-04-10", -2000, "b", None),
            occurrence("2027-04-20", 3000, "a", None),
        ],
        Vec::new(),
        "2027-04-01",
        1,
    );

    assert_matches(
        &serde_json::to_value(&result.total[0]).expect("a month"),
        &json!({"min": -2000, "minDate": "2027-04-10", "close": 1000}),
    );
}

#[test]
fn forecast_projector_grows_an_account_by_a_twelfth_of_its_rate_each_whole_month() {
    let broker = ProjectionAccount {
        annual_rate_bps: Some(500),
        ..account("broker", 1_200_000)
    };
    let months = projection(vec![broker], Vec::new(), Vec::new(), "2027-04-10", 3)
        .accounts
        .remove(0)
        .months;

    assert_eq!(
        months.iter().map(|month| month.growth).collect::<Vec<_>>(),
        [0, 5000, 5020]
    );
    assert_eq!(
        months.iter().map(|month| month.close).collect::<Vec<_>>(),
        [1_200_000, 1_205_000, 1_210_020]
    );
}

#[test]
fn forecast_projector_truncates_the_growth_of_a_negative_balance_toward_zero() {
    let overdrawn = ProjectionAccount {
        annual_rate_bps: Some(50),
        ..account("overdrawn", -100)
    };
    let months = projection(vec![overdrawn], Vec::new(), Vec::new(), "2027-04-01", 1)
        .accounts
        .remove(0)
        .months;

    assert_eq!(months[0].growth, 0);
}

#[test]
fn forecast_projector_carries_the_wanted_minimum_balance_through() {
    let current = ProjectionAccount {
        minimum_balance: Some(20000),
        ..account("current", 0)
    };

    let result = projection(vec![current], Vec::new(), Vec::new(), "2027-04-01", 1);

    assert_eq!(result.accounts[0].minimum_balance, Some(20000));
}

#[test]
fn forecast_projector_projects_the_start_month_and_the_horizon_after_it() {
    let result = projection(vec![account("current", 0)], Vec::new(), Vec::new(), "2027-11-20", 3);

    assert_eq!(
        result
            .total
            .iter()
            .map(|month| month.month.as_str())
            .collect::<Vec<_>>(),
        ["2027-11", "2027-12", "2028-01"]
    );
}

fn income(amount: i64, category: Option<&str>, day: i64) -> MonthlyEstimate {
    MonthlyEstimate {
        kind: ForecastEstimateKind::Income,
        category_id: category.map(str::to_owned),
        day: Some(day),
        ..MonthlyEstimate::expense("current", "2027-04", amount)
    }
}

#[test]
fn forecast_projector_lands_estimated_income_whole_on_its_day() {
    let month = first_month(
        vec![account("current", 10000)],
        Vec::new(),
        vec![
            income(250_000, Some("salary"), 27),
            MonthlyEstimate::expense("current", "2027-04", 30000),
        ],
    );

    assert_matches(
        &month,
        &json!({
            "min": -16000, "minDate": "2027-04-26", "close": 230_000, "income": 250_000,
            "expenses": 30000, "estimated": 30000, "estimatedIncome": 250_000,
        }),
    );
}

#[test]
fn forecast_projector_bands_40_percent_of_the_spend_and_10_of_the_income() {
    let month = first_month(
        vec![account("current", 0)],
        Vec::new(),
        vec![
            income(200_000, None, 1),
            MonthlyEstimate::expense("current", "2027-04", 50000),
        ],
    );

    assert_eq!(month["band"], 40000);
    assert_eq!(
        month["pessimisticMin"].as_i64(),
        month["min"].as_i64().map(|min| min - 40000)
    );
}

fn alert_month(month: &str, min: i64, pessimistic_min: i64, min_day: &str) -> ProjectedMonth {
    ProjectedMonth {
        month: month.to_owned(),
        min,
        min_date: Some(day(&format!("{month}{min_day}"))),
        pessimistic_min,
        ..ProjectedMonth::default()
    }
}

#[test]
fn forecast_alerts_read_the_lowest_month_below_zero_as_a_strong_problem() {
    let months = [
        alert_month("2026-12", 5000, 1000, "-15"),
        alert_month("2027-01", -200, -900, "-15"),
        alert_month("2027-02", -1500, -2000, "-27"),
    ];

    assert_eq!(
        alerts::evaluate(&months, Some(0)),
        AlertSummary {
            level: Some(ForecastAlertLevel::Strong),
            month: Some("2027-02".to_owned()),
            min: Some(-1500),
            min_date: Some(date(2027, 2, 27)),
            soft_months: Vec::new(),
        }
    );
}

#[test]
fn forecast_alerts_read_a_month_below_the_wanted_minimum_as_strong() {
    let months = [alert_month("2026-12", 20000, 15000, "-15")];

    assert_eq!(
        alerts::evaluate(&months, Some(30000)).level,
        Some(ForecastAlertLevel::Strong)
    );
}

#[test]
fn forecast_alerts_read_a_month_only_the_worst_case_breaks_as_soft() {
    let months = [
        alert_month("2026-12", 5000, -100, "-15"),
        alert_month("2027-01", 9000, 2000, "-15"),
    ];

    let summary = alerts::evaluate(&months, Some(0));

    assert_eq!(summary.level, Some(ForecastAlertLevel::Soft));
    assert_eq!(summary.month, None);
    assert_eq!(summary.soft_months, ["2026-12"]);
}

#[test]
fn forecast_alerts_read_months_that_hold_up_as_fine() {
    assert_eq!(
        alerts::evaluate(&[alert_month("2026-12", 5000, 100, "-15")], Some(0)).level,
        None
    );
}

#[test]
fn forecast_alerts_count_the_months_with_a_strong_problem() {
    let months = [
        alert_month("2026-12", -1, -1, "-15"),
        alert_month("2027-01", 100, -50, "-15"),
        alert_month("2027-02", 400, 400, "-15"),
    ];

    assert_eq!(alerts::strong_count(&months, Some(0)), 1);
    assert_eq!(alerts::strong_count(&months, Some(500)), 3);
}

#[test]
fn forecast_alerts_never_warn_without_a_threshold() {
    let months = [alert_month("2026-12", -90000, -95000, "-15")];

    assert_eq!(alerts::evaluate(&months, None).level, None);
    assert_eq!(alerts::strong_count(&months, None), 0);
}

#[test]
fn forecast_alerts_hold_only_checking_and_savings_to_a_threshold() {
    for (account_type, minimum, threshold) in [
        (AccountType::Checking, None, Some(0)),
        (AccountType::Checking, Some(30000), Some(30000)),
        (AccountType::Savings, None, Some(0)),
        (AccountType::CreditCard, None, None),
        (AccountType::Loan, None, None),
        (AccountType::CreditCard, Some(-100_000), None),
        (AccountType::Investment, None, None),
        (AccountType::Investment, Some(30000), None),
        (AccountType::Retirement, None, None),
        (AccountType::Others, Some(30000), None),
        (AccountType::RealEstate, None, None),
    ] {
        assert_eq!(alerts::threshold(account_type, minimum), threshold, "{account_type:?}");
    }
}

#[test]
fn forecast_alerts_rate_one_month_by_the_same_rule() {
    for (min, pessimistic_min, threshold, level) in [
        (-1, -1, Some(0), Some(ForecastAlertLevel::Strong)),
        (0, 0, Some(0), None),
        (29_999, 29_999, Some(30_000), Some(ForecastAlertLevel::Strong)),
        (10_000, -1, Some(0), Some(ForecastAlertLevel::Soft)),
        (10_000, 0, Some(0), None),
        (-90_000, -95_000, None, None),
    ] {
        assert_eq!(
            alerts::level_of(&alert_month("2027-04", min, pessimistic_min, "-15"), threshold),
            level,
            "{min} / {pessimistic_min} against {threshold:?}"
        );
    }
}

fn trend(balances: &[(i64, i64)]) -> BalanceTrend {
    fit(&balances.iter().copied().collect())
}

#[test]
fn balance_trend_fits_the_slope_and_the_residuals_deviation() {
    let fitted = trend(&[(0, 0), (1, 100), (2, 200), (3, 400)]);

    assert_eq!(
        fitted,
        BalanceTrend {
            monthly_slope: Some(130),
            band: Some(27),
            points: 4
        }
    );
    assert!(fitted.is_projected());
}

#[test]
fn balance_trend_rounds_the_slope_half_away_from_zero() {
    assert_eq!(trend(&[(0, 0), (1, 2), (2, 6), (3, 7)]).monthly_slope, Some(3));
    assert_eq!(trend(&[(0, 0), (1, -2), (2, -6), (3, -7)]).monthly_slope, Some(-3));
}

#[test]
fn balance_trend_keeps_the_months_a_gap_leaves_out_apart() {
    assert_eq!(
        trend(&[(0, 10000), (3, 13000), (4, 14000), (7, 17000)]),
        BalanceTrend {
            monthly_slope: Some(1000),
            band: Some(0),
            points: 4
        }
    );
}

#[test]
fn balance_trend_draws_no_line_through_fewer_than_four_months() {
    let fitted = trend(&[(9, 10000), (10, 20000), (11, 30000)]);

    assert!(!fitted.is_projected());
    assert_eq!(
        serde_json::to_value(fitted).expect("a trend"),
        json!({"monthly": null, "band": null, "points": 3})
    );
}

/// The fixtures `tests/Fixtures/forecast-parity.json` the PHP and TypeScript engines share.
fn shared_fixtures() -> Vec<Value> {
    serde_json::from_str(include_str!("../../tests/Fixtures/forecast-parity.json")).expect("the shared fixtures")
}

fn expand_input(input: &Value) -> Vec<Occurrence> {
    let items: Vec<ExpandableItem> = serde_json::from_value(input["items"].clone()).expect("the lines");
    let start = day(input["startDate"].as_str().expect("a start date"));
    let horizon = i32::try_from(input["horizonMonths"].as_i64().expect("a horizon")).expect("a few months");

    expand(&items, start, horizon_end(start, horizon))
}

fn project_input(input: &Value, occurrences: &[Occurrence]) -> Projection {
    let mut input = input.clone();
    input["occurrences"] = serde_json::to_value(occurrences).expect("the occurrences");

    project(&serde_json::from_value(input).expect("a projection input"))
}

#[test]
fn forecast_engine_matches_the_shared_client_fixtures() {
    for fixture in shared_fixtures() {
        let name = &fixture["name"];
        let occurrences = expand_input(&fixture["input"]);
        assert_eq!(
            serde_json::to_value(&occurrences).expect("the occurrences"),
            fixture["expected"]["occurrences"],
            "{name}"
        );

        let projection = project_input(&fixture["input"], &occurrences);
        assert_eq!(
            serde_json::to_value(&projection).expect("the projection"),
            fixture["expected"]["projection"],
            "{name}"
        );
    }
}

#[test]
fn forecast_engine_keeps_the_mockup_scenarios_figures() {
    let fixture = shared_fixtures()
        .into_iter()
        .find(|fixture| {
            fixture["name"] == "mockup scenario: current account dips to -155 in April, 12 in May, 209 in June"
        })
        .expect("the mockup scenario");
    let projection = project_input(&fixture["input"], &expand_input(&fixture["input"]));

    assert_eq!(projection.accounts[0].account_id, "current");
    assert_eq!(
        projection.accounts[0]
            .months
            .iter()
            .map(|month| month.min)
            .collect::<Vec<_>>(),
        [-15500, 1200, 20900]
    );
    assert_eq!(
        projection.total.iter().map(|month| month.transfers).collect::<Vec<_>>(),
        [0, 0, 0]
    );
}

#[test]
fn forecast_engine_fixtures_cover_every_frequency() {
    let mut frequencies: Vec<ForecastFrequency> = shared_fixtures()
        .iter()
        .flat_map(|fixture| fixture["input"]["items"].as_array().cloned().unwrap_or_default())
        .map(|item| serde_json::from_value(item["frequency"].clone()).expect("a frequency"))
        .collect();
    frequencies.sort_by_key(|frequency| format!("{frequency:?}"));
    frequencies.dedup();

    assert_eq!(frequencies.len(), 6);
}

/// Replays every scenario `fixtures/forecast-engine-by-php.php` worked out in PHP: the same
/// occurrences, the same projection to the minor unit, the same warnings, the same trend fits.
#[test]
fn forecast_engine_matches_php_on_random_scenarios() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/forecast-engine-by-php.json")).expect("the fixture");
    let mut mismatches = Vec::new();

    for (index, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        let items: Vec<ExpandableItem> = serde_json::from_value(scenario["items"].clone()).expect("the lines");
        let input: ProjectionInput = serde_json::from_value(scenario["input"].clone()).expect("an input");
        let occurrences = expand(
            &items,
            input.start_date,
            horizon_end(input.start_date, input.horizon_months),
        );
        if serde_json::to_value(&occurrences).expect("occurrences") != scenario["occurrences"] {
            mismatches.push(format!("scenario {index}: occurrences"));
        }

        let projection = project(&input);
        if serde_json::to_value(&projection).expect("a projection") != scenario["projection"] {
            mismatches.push(format!("scenario {index}: projection"));
        }

        for (account, expected) in projection
            .accounts
            .iter()
            .zip(scenario["alerts"].as_array().expect("alerts"))
        {
            let threshold = expected["threshold"].as_i64();
            let account_type: AccountType = serde_json::from_value(expected["type"].clone()).expect("a type");
            let visible = usize::try_from(expected["visible"].as_u64().expect("a count")).expect("a few months");
            let levels: Vec<Option<ForecastAlertLevel>> = account
                .months
                .iter()
                .map(|month| alerts::level_of(month, threshold))
                .collect();

            let same = alerts::threshold(account_type, expected["minimumBalance"].as_i64()) == threshold
                && serde_json::to_value(alerts::evaluate(&account.months[..visible], threshold))
                    .expect("an evaluation")
                    == expected["evaluation"]
                && serde_json::to_value(levels).expect("levels") == expected["levels"]
                && Some(alerts::strong_count(&account.months, threshold) as u64) == expected["strongCount"].as_u64();
            if !same {
                mismatches.push(format!("scenario {index}: alerts of {}", account.account_id));
            }
        }
    }

    for (index, case) in fixture["trends"].as_array().expect("trends").iter().enumerate() {
        let balances: BTreeMap<i64, i64> = case["balances"]
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .map(|(month, balance)| (month.parse().expect("an index"), balance.as_i64().expect("a balance")))
                    .collect()
            })
            .unwrap_or_default();
        if serde_json::to_value(fit(&balances)).expect("a trend") != case["trend"] {
            mismatches.push(format!("trend {index}"));
        }
    }

    assert!(mismatches.is_empty(), "{} mismatches: {mismatches:?}", mismatches.len());
}
