//! When the schedule's entries are due: PHP's cron expressions read in the entry's timezone
//! (`->timezone('Europe/Madrid')`), across daylight saving changes.

use app::console::{MADRID, local_time_matches};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;

/// Whether `expression` is due at the UTC instant `utc`, read in `timezone`.
fn due(expression: &str, timezone: &str, utc: &str) -> bool {
    let fields: Vec<String> = expression.split_whitespace().map(str::to_owned).collect();
    let local = utc
        .parse::<Timestamp>()
        .unwrap()
        .to_zoned_datetime(TimeZone::get(timezone).unwrap())
        .datetime();

    local_time_matches(&fields, local)
}

#[test]
fn a_madrid_morning_entry_follows_daylight_saving() {
    // `demo:reset --press`: dailyAt('04:00')->timezone('Europe/Madrid').
    assert!(due("0 4 * * *", MADRID, "2026-01-15T03:00:00Z"), "winter: UTC+1");
    assert!(!due("0 4 * * *", MADRID, "2026-01-15T02:00:00Z"));
    assert!(due("0 4 * * *", MADRID, "2026-07-15T02:00:00Z"), "summer: UTC+2");
    assert!(!due("0 4 * * *", MADRID, "2026-07-15T03:00:00Z"));
    assert!(!due("0 4 * * *", MADRID, "2026-07-15T02:01:00Z"));
}

#[test]
fn a_monthly_madrid_entry_runs_on_the_local_first_of_the_month() {
    // `email:user-emails-report`: monthlyOn(1, '09:05') in Madrid.
    assert!(due("5 9 1 * *", MADRID, "2026-12-01T08:05:00Z"));
    assert!(!due("5 9 1 * *", MADRID, "2026-12-02T08:05:00Z"));
    // `real-estate:apply-revaluation`: monthlyOn(1, '00:00') in UTC.
    assert!(due("0 0 1 * *", "UTC", "2026-12-01T00:00:00Z"));
    assert!(
        !due("0 0 1 * *", MADRID, "2026-12-01T00:00:00Z"),
        "already 01:00 in Madrid"
    );
}

#[test]
fn a_dated_campaign_fires_once_a_year_on_its_day() {
    // Black Friday 2026: cron('0 9 27 11 *') in Madrid.
    assert!(due("0 9 27 11 *", MADRID, "2026-11-27T08:00:00Z"));
    assert!(!due("0 9 27 11 *", MADRID, "2026-11-28T08:00:00Z"));
    assert!(!due("0 9 27 11 *", MADRID, "2026-10-27T08:00:00Z"));
}

#[test]
fn steps_lists_ranges_and_weekdays_match_as_cron_reads_them() {
    // `banking:sync`: everySixHours().
    for hour in ["00", "06", "12", "18"] {
        assert!(due("0 */6 * * *", "UTC", &format!("2026-03-10T{hour}:00:00Z")));
    }
    assert!(!due("0 */6 * * *", "UTC", "2026-03-10T07:00:00Z"));
    // `banks:check-logos`: weekly(), Sunday at midnight; 7 is Sunday too.
    assert!(due("0 0 * * 0", "UTC", "2026-03-08T00:00:00Z"));
    assert!(due("0 0 * * 7", "UTC", "2026-03-08T00:00:00Z"));
    assert!(!due("0 0 * * 0", "UTC", "2026-03-09T00:00:00Z"));
    assert!(due("15,45 8-10 * * 1-5", "UTC", "2026-03-09T09:45:00Z"));
    assert!(!due("15,45 8-10 * * 1-5", "UTC", "2026-03-09T11:45:00Z"));
    // Day of month and day of week both restricted: either one is enough.
    assert!(due("0 0 1 * 1", "UTC", "2026-03-09T00:00:00Z"));
    // `newsletters:send-scheduled`: everyMinute().
    assert!(due("* * * * *", "UTC", "2026-03-09T13:37:00Z"));
}

#[test]
#[should_panic(expected = "isn't a five-field numeric cron expression")]
fn an_expression_the_reader_cant_parse_stops_the_app_instead_of_never_running() {
    let mut schedule = laravel::schedule::Schedule::default();
    app::console::in_timezone(schedule.command("demo:reset"), "0 8 * * MON-FRI", MADRID);
}

/// The commands that close a period at each owner's midnight run every hour, and a run holds a lock
/// that expires within the hour, so one that died doesn't stop the next day's.
#[laravel::test]
async fn the_commands_that_close_periods_run_hourly_with_a_lock_that_expires_within_the_hour(
    app: Application,
) -> laravel::Result<()> {
    let listed = app.command("schedule:list").await;
    listed.assert_successful();
    for command in ["budgets:generate-periods", "savings-goals:generate-periods"] {
        let lines: Vec<String> = listed
            .output()
            .lines()
            .filter(|line| line.contains(command))
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with(&format!("{command} 0 * * * *")), "{lines:?}");
    }

    let now: Timestamp = "2026-10-15T05:00:00Z".parse()?;
    app.travel_to(now);
    let _mail = laravel::mail::fake();
    let _http = laravel::http::client::fake();
    // A run gives its lock back when it ends: refused, the lock stays to be read.
    laravel::db::manager().before_executing(|query| {
        if query.sql.starts_with("delete from `cache_locks`") {
            return Err(laravel::Error::msg("The run died"));
        }

        Ok(())
    });
    app.command("schedule:run").await;

    // Locks are written outside the test's transaction, so they are read and cleared outside it too.
    // The table goes unquoted to get past the refusal above.
    let connection = laravel::db::default_connection()?.outside_transaction();
    let expirations: Vec<i64> = connection.table("cache_locks").pluck("expiration").await?;
    connection.query("delete from cache_locks").delete().await?;

    // Both, plus `forecast:refresh`, which has the same one.
    let within_the_hour = now.as_second() + 3_600;
    let expiring = expirations.iter().filter(|&&at| at == within_the_hour).count();
    assert_eq!(expiring, 3, "{expirations:?}");

    Ok(())
}
