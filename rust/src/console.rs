//! The schedule of `routes/console.php`, which `schedule:work` (or `schedule:run` every minute)
//! runs. A PHP entry is ported once the command it runs is: "Queue and scheduler" in
//! `rust/README.md` lists the entries still to port and the task that ports each.

pub mod achievements;
pub mod agent_db;
pub mod ai;
pub mod ai_eval;
pub mod api_docs;
pub mod backfills;
pub mod bank_health;
pub mod bank_logo;
pub mod bank_notices;
pub mod banking;
pub mod banks;
pub mod budgets;
pub mod categories;
pub mod daily_balances;
pub mod demo;
pub mod drip;
pub mod failed_jobs;
pub mod features;
pub mod forecast;
pub mod forecast_backtest;
pub mod integration_requests;
pub mod monthly_balances;
pub mod monthly_summary;
pub mod newsletters;
pub mod console_output;
pub mod prune;
pub mod resend;
pub mod savings_goals;
pub mod schema;
pub mod sessions;
pub mod stats;
pub mod stripe;
pub mod subscription_funnel;
pub mod test_emails;
pub mod update_emails;
pub mod usage_stats;
pub mod user_emails_report;
pub mod user_setup;
pub mod users;
pub mod wayfinder;

use laravel::schedule::{self, Schedule, Task};
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::DateTime;
use laravel::time::tz::TimeZone;

/// The timezone of the PHP entries that call `->timezone('Europe/Madrid')`.
pub const MADRID: &str = "Europe/Madrid";

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    // The locks need a store every `schedule:run` shares: PHP's `cache_locks` table.
    schedule.use_cache("database");

    // @parity schedule:budgets:generate-periods
    command(schedule, "budgets:generate-periods")
        .hourly()
        .without_overlapping_for(60.minutes());

    // @parity schedule:savings-goals:generate-periods
    command(schedule, "savings-goals:generate-periods")
        .hourly()
        .without_overlapping_for(60.minutes());

    // @parity schedule:forecast:refresh
    command(schedule, "forecast:refresh")
        .hourly()
        .without_overlapping_for(60.minutes());

    // @parity schedule:email:inactive-no-bank
    in_timezone(command(schedule, "email:inactive-no-bank"), "45 9 * * *", MADRID);

    // @parity schedule:email:inactive-banked
    in_timezone(command(schedule, "email:inactive-banked"), "47 9 * * *", MADRID);

    // @parity schedule:banking:health --email
    in_timezone(command(schedule, "banking:health --email"), "30 9 * * *", MADRID);

    // @parity schedule:email:connection-expiring
    in_timezone(command(schedule, "email:connection-expiring"), "50 9 * * *", MADRID);

    // @parity schedule:email:bank-reconnect
    in_timezone(command(schedule, "email:bank-reconnect"), "52 9 * * *", MADRID);

    // @parity schedule:email:subscription-resuming
    in_timezone(command(schedule, "email:subscription-resuming"), "55 9 * * *", MADRID);

    // @parity schedule:email:paywall-follow-up
    in_timezone(command(schedule, "email:paywall-follow-up"), "0 10 * * *", MADRID);

    // @parity schedule:email:payment-failed-reminders
    in_timezone(
        command(schedule, "email:payment-failed-reminders"),
        "5 10 * * *",
        MADRID,
    );

    // @parity schedule:email:ai-consent-follow-up
    in_timezone(command(schedule, "email:ai-consent-follow-up"), "15 10 * * *", MADRID);

    // @parity schedule:stats:daily-report
    in_timezone(command(schedule, "stats:daily-report"), "0 9 * * *", MADRID);

    // @parity schedule:stats:ai-cohort-report
    in_timezone(command(schedule, "stats:ai-cohort-report"), "0 9 1 * *", MADRID);

    // @parity schedule:email:user-emails-report
    in_timezone(command(schedule, "email:user-emails-report"), "5 9 1 * *", MADRID);

    // The press account keeps itself alive: every reset re-derives its year of data from today,
    // and provisions it on the first run, once its password is set.
    // @parity schedule:demo:reset --press
    in_timezone(command(schedule, "demo:reset --press"), "0 4 * * *", MADRID).when(demo::press_account_configured);

    // The reviewer account needs the same refresh, once its password is set.
    // @parity schedule:demo:reset --review
    in_timezone(command(schedule, "demo:reset --review"), "10 4 * * *", MADRID).when(demo::review_account_configured);

    // @parity schedule:achievements:sweep
    in_timezone(command(schedule, "achievements:sweep"), "30 4 * * *", MADRID);

    // @parity schedule:banking:sync
    command(schedule, "banking:sync").every_six_hours();

    // @parity schedule:banks:check-logos
    command(schedule, "banks:check-logos").weekly();

    // @parity schedule:banking:cancel-free-enablebanking
    command(schedule, "banking:cancel-free-enablebanking").last_day_of_month("18:00");

    // Hourly, because the send hour is each reader's own: a pass picks whoever it is now 9am for.
    // @parity schedule:email:monthly-summary
    command(schedule, "email:monthly-summary").hourly();

    // @parity schedule:newsletters:send-scheduled
    command(schedule, "newsletters:send-scheduled")
        .every_minute()
        .without_overlapping();

    // @parity schedule:real-estate:apply-revaluation
    command(schedule, "real-estate:apply-revaluation").monthly_on(1, "00:00");

    // @parity schedule:loans:generate-balances
    command(schedule, "loans:generate-balances").monthly_on(1, "00:00");

    // @parity schedule:model:prune --model='App\Models\Import'
    in_timezone(
        command(schedule, r"model:prune --model='App\Models\Import'"),
        "45 4 * * *",
        MADRID,
    );

    // @parity schedule:model:prune --model='App\Models\ApiRequest'
    in_timezone(
        command(schedule, r"model:prune --model='App\Models\ApiRequest'"),
        "50 4 * * *",
        MADRID,
    );

    // Not in PHP's schedule: each claim of `command()` below is a row nothing else deletes.
    command(schedule, "cache:prune database").daily_at("03:35");

    for (line, expression) in BLACK_FRIDAY_SENDS {
        in_timezone(command(schedule, line), expression, MADRID)
            .when(|| async { in_black_friday_year(laravel::now().timestamp()) });
    }
}

/// Schedules a command line, as `schedule.command` does, to run once each time it's due even with two
/// schedulers up: a deploy keeps the old worker running until the new one is healthy. Whichever gets
/// there first claims the minute, and keeps it after it ends. Every entry goes through here.
fn command<'a>(schedule: &'a mut Schedule, line: &str) -> &'a mut Task {
    schedule.command(line).on_one_runner()
}

/// The Black Friday campaign: the offer the morning it opens, and a reminder on its last day, each
/// a command line and the cron expression it runs at in Madrid.
pub const BLACK_FRIDAY_SENDS: [(&str, &str); 2] = [
    (
        // @parity schedule:email:update 'black-friday-2026' --audience='unsubscribed' --subject='40% off Whisper Money until 1 December' --exclude-demo --no-interaction
        "email:update 'black-friday-2026' --audience='unsubscribed' --subject='40% off Whisper Money until 1 December' --exclude-demo --no-interaction",
        "0 9 27 11 *",
    ),
    (
        // @parity schedule:email:update 'black-friday-last-day-2026' --audience='unsubscribed' --subject='Last day: 40% off ends tonight' --exclude-demo --no-interaction
        "email:update 'black-friday-last-day-2026' --audience='unsubscribed' --subject='Last day: 40% off ends tonight' --exclude-demo --no-interaction",
        "0 9 1 12 *",
    ),
];

/// Whether `now` falls in 2026 in Madrid: the campaign's copy is dated, so a cron left in place
/// mustn't mail it again a year later.
#[must_use]
pub fn in_black_friday_year(now: Timestamp) -> bool {
    TimeZone::get(MADRID).is_ok_and(|zone| now.to_zoned_datetime(zone).year() == 2026)
}

/// Runs `task` when `expression`, a five-field cron expression, matches the time in `timezone`, as
/// PHP's `->cron($expression)->timezone($timezone)` does. The framework evaluates schedules in UTC,
/// so the task is due every UTC minute the expression's minute field allows, and a filter checks
/// the other fields against the local time. That keeps it right across daylight saving changes,
/// for zones whose offset is a whole number of hours, as Madrid's is.
///
/// # Panics
///
/// When `expression` isn't five numeric cron fields (no names, `L`, `W` or `#`) or `timezone`
/// isn't an IANA zone, at startup, so an entry can't silently never run.
pub fn in_timezone<'a>(task: &'a mut Task, expression: &str, timezone: &str) -> &'a mut Task {
    let fields: Vec<String> = expression.split_whitespace().map(str::to_owned).collect();
    assert!(
        fields.len() == 5 && fields.iter().all(|field| field_ranges(field, 0).is_some()),
        "`{expression}` isn't a five-field numeric cron expression"
    );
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
    field_ranges(field, first).is_some_and(|ranges| {
        ranges
            .into_iter()
            .any(|(low, high, step)| value >= low && value <= high && (value - low) % step == 0)
    })
}

/// A cron field as `(low, high, step)` ranges, or `None` for syntax this reader doesn't know
/// (names such as `MON`, `L`, `W`, `#`, `?`).
fn field_ranges(field: &str, first: i64) -> Option<Vec<(i64, i64, i64)>> {
    field
        .split(',')
        .map(|part| {
            let (range, step) = match part.split_once('/') {
                Some((range, step)) => (range, step.parse::<i64>().ok().filter(|step| *step > 0)?),
                None => (part, 1),
            };
            let (low, high) = match (range, range.split_once('-')) {
                ("*", _) => (first, i64::MAX),
                (_, Some((low, high))) => (low.parse().ok()?, high.parse().ok()?),
                (single, None) if step > 1 => (single.parse().ok()?, i64::MAX),
                (single, None) => (single.parse().ok()?, single.parse().ok()?),
            };

            Some((low, high, step))
        })
        .collect()
}
