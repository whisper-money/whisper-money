//! `App\Services\Stats\StuckCohortReportCollector`: this week's paywall stuck cohort, saved as the
//! day's snapshot and compared with the latest earlier one.
//!
//! A user is stuck when they finished onboarding and have a banking connection that isn't
//! deleted, but no valid subscription: active, trialing or past due, or canceled and still in its
//! grace period. The share is over the onboarded users, the population that reached the paywall.
//! Deleted users and connections are left out, as the models' `SoftDeletes` scopes leave them out
//! in PHP.

use std::str::FromStr;

use laravel::db;
use laravel::model::create;
use laravel::numeric::Decimal;

use crate::models::StuckCohortSnapshot;
use crate::support::money::round_half_away_to;

/// What `collect()` returns: the day's snapshot, the one before it and how far it moved.
pub struct Report {
    pub snapshot: StuckCohortSnapshot,
    pub previous: Option<StuckCohortSnapshot>,
    /// Percentage points since `previous`, rounded to two places.
    pub pct_delta: Option<f64>,
    pub stuck_delta: Option<i64>,
}

impl Report {
    /// The day's share, as PHP holds it once saved: the float it computed.
    #[must_use]
    pub fn stuck_pct(&self) -> f64 {
        decimal_as_float(&self.snapshot.stuck_pct)
    }
}

/// `collect()`: counts today's cohort, upserts the day's snapshot and compares it.
///
/// # Errors
///
/// When the database can't be read or written.
pub async fn collect() -> laravel::Result<Report> {
    let now = laravel::now().timestamp();
    let today = now.to_zoned_datetime(laravel::time::tz::TimeZone::UTC).date();

    let onboarded_count = count(
        "select count(*) from users where onboarded_at is not null and deleted_at is null".to_owned(),
        None,
    )
    .await?;
    let stuck_count = count(
        "select count(*) from users where onboarded_at is not null and users.deleted_at is null \
         and exists (select 1 from banking_connections where banking_connections.user_id = users.id \
             and banking_connections.deleted_at is null) \
         and not exists (select 1 from subscriptions where subscriptions.user_id = users.id \
             and (subscriptions.stripe_status in ('active', 'trialing', 'past_due') \
                 or (subscriptions.stripe_status = 'canceled' and subscriptions.ends_at > ?)))"
            .to_owned(),
        Some(now),
    )
    .await?;

    #[allow(clippy::cast_precision_loss, reason = "user counts are far below 2^52")]
    let stuck_pct = if onboarded_count > 0 {
        round_half_away_to(stuck_count as f64 / onboarded_count as f64 * 100.0, 2)
    } else {
        0.0
    };

    let previous = StuckCohortSnapshot::query()
        .filter(StuckCohortSnapshot::date.lt(today))
        .order_by(StuckCohortSnapshot::date.desc())
        .first()
        .await?;

    let snapshot = StuckCohortSnapshot::update_or_create(
        StuckCohortSnapshot::date.eq(today),
        create!(StuckCohortSnapshot {
            date: today,
            onboarded_count: u32::try_from(onboarded_count)?,
            stuck_count: u32::try_from(stuck_count)?,
            stuck_pct: Decimal::from_str(&stuck_pct.to_string())?,
            ..
        }),
    )
    .await?;

    let pct_delta = previous
        .as_ref()
        .map(|previous| round_half_away_to(stuck_pct - decimal_as_float(&previous.stuck_pct), 2));
    let stuck_delta = previous
        .as_ref()
        .map(|previous| stuck_count - i64::from(previous.stuck_count));

    Ok(Report {
        snapshot,
        previous,
        pct_delta,
        stuck_delta,
    })
}

/// A count read with raw SQL, `binding` on its one `?`.
async fn count(sql: String, binding: Option<laravel::time::Timestamp>) -> laravel::Result<i64> {
    let mut query = db::default_connection()?.query(db::AssertSqlSafe(sql));
    if let Some(binding) = binding {
        query = query.bind(binding);
    }

    Ok(query.scalar::<i64>().await?.unwrap_or_default())
}

/// The `float` cast PHP reads `stuck_pct` through.
fn decimal_as_float(value: &Decimal) -> f64 {
    value.to_string().parse().unwrap_or_default()
}
