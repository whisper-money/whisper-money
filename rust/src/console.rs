//! The schedule of `routes/console.php`, which `schedule:work` (or `schedule:run` every minute)
//! runs. A PHP entry is ported once the command it runs is: "Queue and scheduler" in
//! `rust/README.md` lists the entries still to port and the task that ports each.

use laravel::schedule::{self, Schedule, Task};
use laravel::time::civil::DateTime;
use laravel::time::tz::TimeZone;

/// The timezone of the PHP entries that call `->timezone('Europe/Madrid')`.
pub const MADRID: &str = "Europe/Madrid";

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    // Overlap locks need a store every `schedule:run` shares: PHP's `cache_locks` table.
    schedule.use_cache("database");
}

/// Runs `task` when `expression`, a five-field cron expression, matches the time in `timezone`, as
/// PHP's `->cron($expression)->timezone($timezone)` does. The framework evaluates schedules in UTC,
/// so the task is due every UTC minute the expression's minute field allows, and a filter checks
/// the other fields against the local time. That keeps it right across daylight saving changes,
/// for zones whose offset is a whole number of hours, as Madrid's is.
///
/// # Panics
///
/// When `expression` doesn't have five fields or `timezone` isn't an IANA zone, at startup.
pub fn in_timezone<'a>(task: &'a mut Task, expression: &str, timezone: &str) -> &'a mut Task {
    let fields: Vec<String> = expression.split_whitespace().map(str::to_owned).collect();
    assert!(fields.len() == 5, "`{expression}` isn't a five-field cron expression");
    let zone = TimeZone::get(timezone).unwrap_or_else(|error| panic!("`{timezone}`: {error}"));

    task.cron(format!("{} * * * *", fields[0])).when(move || {
        let (fields, zone) = (fields.clone(), zone.clone());
        async move { local_time_matches(&fields, laravel::now().timestamp().to_zoned_datetime(zone).datetime()) }
    })
}

/// Whether the hour, day of month, month and day of week fields of a cron expression match `time`.
/// Day of month and day of week combine as cron (and PHP's `cron-expression`) do: when both are
/// restricted, either matching is enough.
#[must_use]
pub fn local_time_matches(fields: &[String], time: DateTime) -> bool {
    let weekday = i64::from(time.weekday().to_sunday_zero_offset());
    let day_of_month = field_matches(&fields[2], i64::from(time.day()), 1);
    let day_of_week = field_matches(&fields[4], weekday, 0) || (weekday == 0 && field_matches(&fields[4], 7, 0));
    let day = match (fields[2] == "*", fields[4] == "*") {
        (false, false) => day_of_month || day_of_week,
        _ => day_of_month && day_of_week,
    };

    day && field_matches(&fields[0], i64::from(time.minute()), 0)
        && field_matches(&fields[1], i64::from(time.hour()), 0)
        && field_matches(&fields[3], i64::from(time.month()), 1)
}

/// Whether one cron field (`*`, `5`, `1-5`, `*/6`, `0,30`, `8-18/2`) allows `value`. `first` is the
/// field's lowest value, where a `*/n` step starts.
fn field_matches(field: &str, value: i64, first: i64) -> bool {
    field.split(',').any(|part| {
        let (range, step) = part
            .split_once('/')
            .map_or((part, 1), |(range, step)| (range, step.parse().unwrap_or(0)));
        let (low, high) = match range {
            "*" => (first, i64::MAX),
            _ => match range.split_once('-') {
                Some((low, high)) => (low.parse().unwrap_or(-1), high.parse().unwrap_or(-1)),
                None if step > 1 => (range.parse().unwrap_or(-1), i64::MAX),
                None => {
                    let single = range.parse().unwrap_or(-1);
                    (single, single)
                }
            },
        };

        step > 0 && value >= low && value <= high && (value - low) % step == 0
    })
}
