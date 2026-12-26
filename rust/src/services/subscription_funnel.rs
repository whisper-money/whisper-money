//! `App\Services\Stats\SubscriptionFunnelCollector`: the weekly registration -> subscription -> paid
//! funnel, every stage measured from each user's own signup so that weeks are compared at the same age.
//!
//! "Subscribed" is a default subscription started within the window, and "paid" one of those that
//! billed at least once: active, or canceled only after outliving its trial. Both stages look at the
//! same subscriptions, so registered >= subscribed >= paid always holds.

use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime};
use laravel::time::tz::TimeZone;

use crate::config::accounts::Accounts;
use crate::config::ai::AiSuggestions;
use crate::models::User;
use crate::pricing;
use crate::services::weekly_cohorts::{self, start_of_week, week_label, year_week};

/// What the AI summary opening the report is looking at, and which periods it must compare:
/// `SendSubscriptionFunnelReportCommand::SUMMARY_CONTEXT`.
pub const SUMMARY_CONTEXT: &str = include_str!("ai/prompts/subscription_funnel_context.txt");

/// Days after signup a user has to start a subscription.
const SUBSCRIBE_WINDOW_DAYS: i64 = 30;
/// Days a charge is given to go through once the trial is over.
const PAID_SETTLE_BUFFER_DAYS: i64 = 5;
const DEFAULT_WEEKS: i64 = 26;

/// One weekly cohort. A rate is `None` until its horizon has elapsed, or with nobody to divide by.
#[derive(Clone, Debug, PartialEq)]
pub struct Week {
    /// `o-\WW`, such as `2026-W25`.
    pub week: String,
    pub registered: i64,
    pub subscribed: i64,
    pub subscribed_rate: Option<f64>,
    pub paid: i64,
    pub paid_rate: Option<f64>,
    pub trial_to_paid_rate: Option<f64>,
    pub surge: bool,
    pub subscribed_mature: bool,
    pub paid_mature: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub longest_trial_days: i64,
    pub weeks: Vec<Week>,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    registered: i64,
    subscribed: i64,
    paid: i64,
}

#[derive(db::FromRow)]
struct Signup {
    yearweek: i64,
    subscribed: i64,
    paid: i64,
}

/// `collect()`: the last `weeks` cohorts, this week included.
///
/// # Errors
///
/// Fails when the users can't be read.
pub async fn collect(weeks: Option<i64>) -> laravel::Result<Report> {
    let weeks = weeks.unwrap_or(DEFAULT_WEEKS).max(1);
    // A cohort has only finished converting once the slowest plan has billed.
    let longest_trial_days = pricing::PLANS
        .iter()
        .map(|plan| pricing::trial_days(plan))
        .max()
        .unwrap_or(0);
    let now = laravel::now().timestamp().to_zoned_datetime(TimeZone::UTC).datetime();
    let window_start = start_of_week(now.date()).saturating_sub((weeks - 1).weeks());
    let counts = signups(window_start).await?;

    let mut rows: Vec<Week> = (0..weeks)
        .map(|index| {
            let week_start = window_start.saturating_add(index.weeks());
            let counted = counts.get(&year_week(week_start)).copied().unwrap_or_default();

            week(week_start, counted, longest_trial_days, now)
        })
        .collect();
    let registered: Vec<i64> = rows.iter().map(|row| row.registered).collect();
    for (row, surge) in rows.iter_mut().zip(weekly_cohorts::surges(&registered)) {
        row.surge = surge;
    }

    Ok(Report {
        longest_trial_days,
        weeks: rows,
    })
}

/// One cohort's row: its rates are given once their horizon, counted from the week's last moment,
/// has elapsed.
fn week(week_start: Date, counts: Counts, longest_trial_days: i64, now: DateTime) -> Week {
    let week_end = week_start.saturating_add(6.days()).at(23, 59, 59, 999_999_000);
    let has_elapsed = |days: i64| week_end.saturating_add(days.days()) <= now;
    let subscribed_mature = has_elapsed(SUBSCRIBE_WINDOW_DAYS);
    let paid_mature = has_elapsed(SUBSCRIBE_WINDOW_DAYS + longest_trial_days + PAID_SETTLE_BUFFER_DAYS);
    let rate = |count: i64, of: i64, mature: bool| {
        #[allow(clippy::cast_precision_loss, reason = "head counts")]
        let rate = count as f64 / of as f64;
        (mature && of > 0).then_some(rate)
    };

    Week {
        week: week_label(week_start),
        registered: counts.registered,
        subscribed: counts.subscribed,
        subscribed_rate: rate(counts.subscribed, counts.registered, subscribed_mature),
        paid: counts.paid,
        paid_rate: rate(counts.paid, counts.registered, paid_mature),
        trial_to_paid_rate: rate(counts.paid, counts.subscribed, paid_mature),
        surge: false,
        subscribed_mature,
        paid_mature,
    }
}

/// `aggregateUsers()`: per signup week, how many registered, subscribed and paid.
async fn signups(window_start: Date) -> laravel::Result<HashMap<i64, Counts>> {
    let excluded = AiSuggestions::report_excluded_emails().await?;
    let accounts = Accounts::current().await?;
    let started = format!(
        "SELECT 1 FROM subscriptions s WHERE s.user_id = users.id AND s.type = 'default' AND s.created_at <= DATE_ADD(users.created_at, INTERVAL {SUBSCRIBE_WINDOW_DAYS} DAY)"
    );
    let billed = "s.stripe_status = 'active' OR (s.stripe_status = 'canceled' AND s.ends_at IS NOT NULL AND (s.trial_ends_at IS NULL OR s.ends_at > s.trial_ends_at))";

    let query = db::table("users")
        .select([
            db::raw!("YEARWEEK(users.created_at, 3)").alias("yearweek"),
            db::raw!(db::AssertSqlSafe(format!("EXISTS({started})"))).alias("subscribed"),
            db::raw!(db::AssertSqlSafe(format!("EXISTS({started} AND ({billed}))"))).alias("paid"),
        ])
        .filter(User::excluding_shared_accounts(&accounts))
        .filter(col("users.email").is_not_in(&excluded))
        .filter(col("users.created_at").ge(window_start.at(0, 0, 0, 0)))
        .filter(col("users.deleted_at").is_null());

    let mut counts: HashMap<i64, Counts> = HashMap::new();
    for signup in query.get::<Signup>().await? {
        let week = counts.entry(signup.yearweek).or_default();
        week.registered += 1;
        week.subscribed += signup.subscribed;
        week.paid += signup.paid;
    }

    Ok(counts)
}
