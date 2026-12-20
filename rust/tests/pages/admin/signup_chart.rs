//! `SignupChartTest.php`: the admin page's sign-up chart, called directly, at 2026-11-27 12:00
//! UTC.

use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use super::{active_on, chart, point, record_queries, sum, user_created_at, users_created_at};

fn at_the_end_of_november(app: &Application) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);

    Ok(())
}

#[laravel::test]
async fn with_no_period_it_opens_on_the_month_in_progress_by_day_next_to_the_month_before(
    app: Application,
) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    let chart = chart("month", None).await?;

    assert_eq!(chart["period_type"], "month");
    assert_eq!(chart["period"], "2026-11");
    assert_eq!(chart["previous_period"], "2026-10");
    assert_eq!(chart["bucket"], "day");
    assert_eq!(chart["points"].as_array().map(Vec::len), Some(30));
    assert_eq!(
        chart["points"][0],
        json!({
            "start": "2026-11-01",
            "end": "2026-11-01",
            "signups": 0,
            "active_users": 0,
            "previous": { "start": "2026-10-01", "end": "2026-10-01", "signups": 0, "active_users": 0 },
        })
    );

    Ok(())
}

#[laravel::test]
async fn the_days_after_today_are_on_the_axis_with_nothing_drawn(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    let chart = chart("month", None).await?;

    assert_eq!(point(&chart, "2026-11-27")["signups"], 0);
    assert_eq!(point(&chart, "2026-11-28")["signups"], Value::Null);
    assert_eq!(point(&chart, "2026-11-28")["active_users"], Value::Null);
    // The month before is complete, so its side is always drawn.
    assert_eq!(point(&chart, "2026-11-28")["previous"]["signups"], 0);
    assert_eq!(point(&chart, "2026-11-30")["previous"]["start"], "2026-10-30");

    Ok(())
}

#[laravel::test]
async fn a_shorter_previous_period_leaves_the_last_buckets_without_a_previous_side(
    app: Application,
) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    // March has 31 days, February 28.
    let chart = chart("month", Some("2026-03")).await?;

    assert_eq!(chart["points"].as_array().map(Vec::len), Some(31));
    assert_eq!(chart["points"][27]["previous"]["start"], "2026-02-28");
    assert_eq!(chart["points"][28]["previous"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_longer_previous_period_is_cut_to_the_selected_one(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    // November has 30 days, October 31.
    user_created_at("2026-10-31T10:00:00Z").await?;

    let chart = chart("month", Some("2026-11")).await?;

    assert_eq!(chart["points"].as_array().map(Vec::len), Some(30));
    assert_eq!(chart["points"][29]["previous"]["start"], "2026-10-30");

    Ok(())
}

#[laravel::test]
async fn sign_ups_are_counted_on_the_utc_day_they_happened(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    users_created_at(3, "2026-11-25T23:59:00Z").await?;
    user_created_at("2026-11-26T00:00:00Z").await?;
    users_created_at(2, "2026-10-05T12:00:00Z").await?;
    // Before both periods.
    user_created_at("2026-09-30T12:00:00Z").await?;

    let chart = chart("month", None).await?;

    assert_eq!(point(&chart, "2026-11-25")["signups"], 3);
    assert_eq!(point(&chart, "2026-11-26")["signups"], 1);
    assert_eq!(point(&chart, "2026-11-05")["previous"]["signups"], 2);
    assert_eq!(sum(&chart, |point| &point["signups"]), 4);
    assert_eq!(sum(&chart, |point| &point["previous"]["signups"]), 2);

    Ok(())
}

#[laravel::test]
async fn a_bucket_counts_each_user_active_in_the_30_days_up_to_it_once(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    let regular = user_created_at("2026-01-01T00:00:00Z").await?;
    let lapsed = user_created_at("2026-01-01T00:00:00Z").await?;
    for date in ["2026-10-01", "2026-11-01", "2026-11-02", "2026-11-20"] {
        active_on(&regular, date).await?;
    }
    active_on(&lapsed, "2026-10-15").await?;

    let chart = chart("month", None).await?;

    // 2026-11-01's window opens on 2026-10-03: both users are in it.
    assert_eq!(point(&chart, "2026-11-01")["active_users"], 2);
    // 2026-11-13's window opens on 2026-10-15, the lapsed user's last day.
    assert_eq!(point(&chart, "2026-11-13")["active_users"], 2);
    assert_eq!(point(&chart, "2026-11-14")["active_users"], 1);
    assert_eq!(point(&chart, "2026-11-27")["active_users"], 1);
    // 2026-10-01 is the previous side of 2026-11-01.
    assert_eq!(point(&chart, "2026-11-01")["previous"]["active_users"], 1);
    assert_eq!(point(&chart, "2026-11-15")["previous"]["active_users"], 2);

    Ok(())
}

#[laravel::test]
async fn a_quarter_is_drawn_by_day_next_to_the_quarter_before(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    let chart = chart("quarter", Some("2026-Q1")).await?;

    assert_eq!(chart["period"], "2026-Q1");
    assert_eq!(chart["previous_period"], "2025-Q4");
    assert_eq!(chart["bucket"], "day");
    assert_eq!(chart["points"].as_array().map(Vec::len), Some(90));
    assert_eq!(chart["points"][0]["previous"]["start"], "2025-10-01");
    assert_eq!(chart["points"][89]["end"], "2026-03-31");

    Ok(())
}

#[laravel::test]
async fn a_year_is_drawn_by_iso_week_clipped_to_the_year(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    users_created_at(2, "2026-01-03T12:00:00Z").await?;
    user_created_at("2026-01-05T12:00:00Z").await?;
    let active = user_created_at("2025-01-01T00:00:00Z").await?;
    active_on(&active, "2026-11-26").await?;

    let chart = chart("year", Some("2026")).await?;
    let points = chart["points"].as_array().cloned().unwrap_or_default();

    assert_eq!(chart["period"], "2026");
    assert_eq!(chart["previous_period"], "2025");
    assert_eq!(chart["bucket"], "week");
    // 2026-01-01 is a Thursday: the first week is Thu to Sun.
    assert_eq!(
        (&points[0]["start"], &points[0]["end"], &points[0]["signups"]),
        (&json!("2026-01-01"), &json!("2026-01-04"), &json!(2))
    );
    assert_eq!(
        (&points[1]["start"], &points[1]["end"], &points[1]["signups"]),
        (&json!("2026-01-05"), &json!("2026-01-11"), &json!(1))
    );
    // 2025-01-01 is a Wednesday.
    assert_eq!(
        (&points[0]["previous"]["start"], &points[0]["previous"]["end"]),
        (&json!("2025-01-01"), &json!("2025-01-05"))
    );
    assert_eq!(points.last().map(|point| &point["end"]), Some(&json!("2026-12-31")));

    // The week in progress counts active users up to today, not its Sunday.
    assert_eq!(point(&chart, "2026-11-23")["active_users"], 1);
    assert_eq!(point(&chart, "2026-11-30")["active_users"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn an_in_progress_period_is_compared_with_the_same_stretch_of_the_one_before(
    app: Application,
) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    let active = user_created_at("2025-01-01T00:00:00Z").await?;
    active_on(&active, "2026-10-20").await?;
    users_created_at(3, "2026-11-10T12:00:00Z").await?;
    users_created_at(2, "2026-10-10T12:00:00Z").await?;
    // After the 27th: outside the stretch being compared.
    users_created_at(5, "2026-10-29T12:00:00Z").await?;

    assert_eq!(
        chart("month", None).await?["summary"],
        json!({
            "signups": 3,
            "active_users": 0,
            "previous_signups": 2,
            "previous_active_users": 1,
            "in_progress": true,
            "as_of": "2026-11-27",
        })
    );

    Ok(())
}

#[laravel::test]
async fn a_finished_period_is_compared_with_the_whole_one_before(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    users_created_at(5, "2026-09-30T12:00:00Z").await?;
    users_created_at(4, "2026-10-31T12:00:00Z").await?;

    let summary = chart("month", Some("2026-10")).await?["summary"].clone();

    assert_eq!(summary["signups"], 4);
    assert_eq!(summary["previous_signups"], 5);
    assert_eq!(summary["in_progress"], false);
    assert_eq!(summary["as_of"], "2026-10-31");

    Ok(())
}

#[laravel::test]
async fn a_year_in_progress_is_compared_day_for_day_not_by_whole_weeks(app: Application) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    // 2026-11-27 is a Friday; its week in 2025 ran to Sunday 2025-11-30.
    user_created_at("2025-11-26T12:00:00Z").await?;
    users_created_at(4, "2025-11-29T12:00:00Z").await?;

    let summary = chart("year", Some("2026")).await?["summary"].clone();

    assert_eq!(summary["previous_signups"], 1);
    assert_eq!(summary["in_progress"], true);
    // Today, not the Sunday that ends this week's bucket.
    assert_eq!(summary["as_of"], "2026-11-27");

    Ok(())
}

#[laravel::test]
async fn a_period_that_has_not_started_draws_nothing_and_runs_no_activity_query(
    app: Application,
) -> laravel::Result<()> {
    at_the_end_of_november(&app)?;
    let queries = record_queries();

    let chart = chart("month", Some("2027-02")).await?;

    assert!(
        chart["points"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|point| point["signups"].is_null())
    );
    assert_eq!(
        chart["summary"],
        json!({
            "signups": 0,
            "active_users": 0,
            "previous_signups": 0,
            "previous_active_users": 0,
            "in_progress": false,
            "as_of": null,
        })
    );
    let queries = queries.lock().map(|queries| queries.clone()).unwrap_or_default();
    assert!(
        queries.iter().all(|sql| !sql.contains("user_active_days")),
        "{queries:#?}"
    );

    Ok(())
}
