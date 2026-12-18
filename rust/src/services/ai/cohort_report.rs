//! `App\Services\Ai\AiCohortReportCollector`: the weekly cohorts of users eligible for the AI
//! suggestions (retention, trial, paid and AI-consent rates), each measured from the user's own
//! signup so every cohort is compared at the same age.

use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime};
use laravel::time::tz::TimeZone;

use crate::config::accounts::Accounts;
use crate::config::ai::AiSuggestions;
use crate::models::User;

/// What the AI summary opening the report is looking at, and which periods it must compare:
/// `SendAiCohortReportCommand::SUMMARY_CONTEXT`.
pub const SUMMARY_CONTEXT: &str = include_str!("prompts/ai_cohort_report_context.txt");

/// Days after signup a user has to import enough transactions to be eligible.
const ELIGIBILITY_WINDOW_DAYS: i64 = 7;
const RETENTION_DAYS: i64 = 14;
const TRIAL_DAYS: i64 = 14;
const PAID_DAYS: i64 = 30;
/// A week with more than this many times the median eligible volume is a surge.
const SURGE_MULTIPLIER: f64 = 2.5;

/// One weekly cohort. A rate is `None` until its horizon has elapsed, or when nobody is eligible.
#[derive(Clone, Debug, PartialEq)]
pub struct Week {
    /// `o-\WW`, such as `2026-W25`.
    pub week: String,
    pub week_start: Date,
    pub eligible: i64,
    pub retained: i64,
    pub retained_rate: Option<f64>,
    pub trial: i64,
    pub trial_rate: Option<f64>,
    pub paid: i64,
    pub paid_rate: Option<f64>,
    pub ai_accepted: i64,
    pub ai_accepted_rate: Option<f64>,
    /// `pre` or `post` the feature's release.
    pub phase: &'static str,
    pub surge: bool,
    pub retention_mature: bool,
    pub paid_mature: bool,
}

/// The report: when the feature was released (the first AI consent) and the cohorts.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub release_at: Option<Timestamp>,
    pub release_week: Option<String>,
    pub weeks: Vec<Week>,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    eligible: i64,
    retained: i64,
    trial: i64,
    paid: i64,
    ai_accepted: i64,
}

#[derive(db::FromRow)]
struct EligibleUser {
    yearweek: i64,
    retained: i64,
    has_trial: i64,
    has_paid: i64,
    ai_accepted: i64,
}

/// `collect()`: the last `weeks` cohorts (`ai_suggestions.report.weeks` when `None`), this week
/// included.
///
/// # Errors
///
/// Fails when the users or the consents can't be read.
pub async fn collect(weeks: Option<i64>) -> laravel::Result<Report> {
    let weeks = match weeks {
        Some(weeks) => weeks,
        None => AiSuggestions::report_weeks().await?,
    }
    .max(1);
    let now = laravel::now().timestamp().to_zoned_datetime(TimeZone::UTC).datetime();
    let window_start = start_of_week(now.date()).saturating_sub((weeks - 1).weeks());

    let release_at = db::query!("SELECT MIN(accepted_at) FROM ai_consents")
        .scalar::<Option<Timestamp>>()
        .await?
        .flatten();
    let release_week_start = release_at.map(|release| start_of_week(release.to_zoned_datetime(TimeZone::UTC).date()));
    let counts = eligible_users(window_start).await?;

    let mut rows: Vec<Week> = (0..weeks)
        .map(|index| {
            let week_start = window_start.saturating_add(index.weeks());
            let counted = counts.get(&year_week(week_start)).copied().unwrap_or_default();

            week(week_start, counted, release_week_start, now)
        })
        .collect();
    flag_surges(&mut rows);

    Ok(Report {
        release_at,
        release_week: release_week_start.map(week_label),
        weeks: rows,
    })
}

/// One cohort's row: its rates are given once their horizon, counted from the week's last moment,
/// has elapsed.
fn week(week_start: Date, counts: Counts, release_week_start: Option<Date>, now: DateTime) -> Week {
    let week_end = week_start.saturating_add(6.days()).at(23, 59, 59, 999_999_000);
    let retention_mature = week_end.saturating_add(RETENTION_DAYS.days()) <= now;
    let paid_mature = week_end.saturating_add(PAID_DAYS.days()) <= now;
    let rate = |count: i64, mature: bool| {
        #[allow(clippy::cast_precision_loss, reason = "head counts")]
        let rate = count as f64 / counts.eligible as f64;
        (mature && counts.eligible > 0).then_some(rate)
    };

    Week {
        week: week_label(week_start),
        week_start,
        eligible: counts.eligible,
        retained: counts.retained,
        retained_rate: rate(counts.retained, retention_mature),
        trial: counts.trial,
        trial_rate: rate(counts.trial, retention_mature),
        paid: counts.paid,
        paid_rate: rate(counts.paid, paid_mature),
        ai_accepted: counts.ai_accepted,
        ai_accepted_rate: rate(counts.ai_accepted, true),
        phase: match release_week_start {
            Some(release) if week_start >= release => "post",
            _ => "pre",
        },
        surge: false,
        retention_mature,
        paid_mature,
    }
}

/// `aggregateEligibleUsers()`: per signup week, the users who imported enough transactions in their
/// first week, and how many of them kept coming back, trialled, paid and consented to the AI.
async fn eligible_users(window_start: Date) -> laravel::Result<HashMap<i64, Counts>> {
    let threshold = AiSuggestions::eligibility_min_transactions().await?;
    let excluded = AiSuggestions::report_excluded_emails().await?;
    let accounts = Accounts::current().await?;
    let window_start = window_start.at(0, 0, 0, 0);

    let query = db::table("users")
        .select([
            db::raw!("YEARWEEK(users.created_at, 3)").alias("yearweek"),
            db::raw!(db::AssertSqlSafe(format!(
                "(users.last_active_at IS NOT NULL AND users.last_active_at >= DATE_ADD(users.created_at, INTERVAL {RETENTION_DAYS} DAY))"
            )))
            .alias("retained"),
            db::raw!(db::AssertSqlSafe(format!(
                "EXISTS(SELECT 1 FROM subscriptions s WHERE s.user_id = users.id AND s.created_at <= DATE_ADD(users.created_at, INTERVAL {TRIAL_DAYS} DAY))"
            )))
            .alias("has_trial"),
            db::raw!(db::AssertSqlSafe(format!(
                "EXISTS(SELECT 1 FROM subscriptions s WHERE s.user_id = users.id AND s.stripe_status = 'active' AND s.created_at <= DATE_ADD(users.created_at, INTERVAL {PAID_DAYS} DAY))"
            )))
            .alias("has_paid"),
            db::raw!("EXISTS(SELECT 1 FROM ai_consents c WHERE c.user_id = users.id AND c.accepted_at IS NOT NULL)")
                .alias("ai_accepted"),
        ])
        .filter(User::excluding_shared_accounts(&accounts))
        .filter(col("users.email").is_not_in(&excluded))
        .filter(col("users.created_at").ge(window_start))
        .filter(col("users.deleted_at").is_null())
        .filter(db::raw!(db::AssertSqlSafe(format!(
            "(SELECT COUNT(*) FROM transactions WHERE users.id = transactions.user_id AND transactions.created_at <= DATE_ADD(users.created_at, INTERVAL {ELIGIBILITY_WINDOW_DAYS} DAY) AND transactions.deleted_at IS NULL) >= {threshold}"
        ))));

    let mut counts: HashMap<i64, Counts> = HashMap::new();
    for user in query.get::<EligibleUser>().await? {
        let week = counts.entry(user.yearweek).or_default();
        week.eligible += 1;
        week.retained += user.retained;
        week.trial += user.has_trial;
        week.paid += user.has_paid;
        week.ai_accepted += user.ai_accepted;
    }

    Ok(counts)
}

/// `flagSurges()`: a week whose eligible volume is an outlier (a launch, a video) is flagged, so a
/// different acquisition wave isn't read as an organic trend.
fn flag_surges(rows: &mut [Week]) {
    let mut non_zero: Vec<i64> = rows.iter().map(|row| row.eligible).filter(|count| *count > 0).collect();
    non_zero.sort_unstable();
    #[allow(clippy::cast_precision_loss, reason = "head counts")]
    let median = match non_zero.len() {
        0 => return,
        count if count % 2 == 1 => non_zero[count / 2] as f64,
        count => (non_zero[count / 2 - 1] + non_zero[count / 2]) as f64 / 2.0,
    };
    if median <= 0.0 {
        return;
    }

    for row in rows {
        #[allow(clippy::cast_precision_loss, reason = "head counts")]
        let eligible = row.eligible as f64;
        if eligible > SURGE_MULTIPLIER * median {
            row.surge = true;
        }
    }
}

/// `startOfWeek(MONDAY)`.
fn start_of_week(day: Date) -> Date {
    day.saturating_sub(i64::from(day.weekday().to_monday_zero_offset()).days())
}

/// MySQL's `YEARWEEK(…, 3)`: the ISO year and week, as `202625`.
fn year_week(day: Date) -> i64 {
    let iso = day.iso_week_date();
    i64::from(iso.year()) * 100 + i64::from(iso.week())
}

/// `format('o-\WW')`.
fn week_label(day: Date) -> String {
    let iso = day.iso_week_date();
    format!("{}-W{:02}", iso.year(), iso.week())
}
