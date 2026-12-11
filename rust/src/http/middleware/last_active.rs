use laravel::http::{Next, middleware};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::{SignedDuration, Timestamp, civil, tz};

use crate::http::current_user;
use crate::models::{User, UserActiveDay};
use crate::services::achievements::awarder;

/// How long a write holds: within the same day, the next one waits this many seconds.
const THROTTLE_SECONDS: i64 = 300;

#[derive(Clone, Copy)]
enum Span {
    Day,
    Week,
}

impl Span {
    fn length(self) -> SignedDuration {
        SignedDuration::from_hours(match self {
            Self::Day => 24,
            Self::Week => 24 * 7,
        })
    }

    /// Whether two instants fall in the same day, or ISO week, in the timezone.
    fn holds_both(self, first: Timestamp, second: Timestamp, timezone: &tz::TimeZone) -> bool {
        let (first, second) = (
            first.to_zoned_datetime(timezone.clone()).date(),
            second.to_zoned_datetime(timezone.clone()).date(),
        );

        match self {
            Self::Day => first == second,
            Self::Week => {
                let (first, second) = (first.iso_week_date(), second.iso_week_date());

                first.year() == second.year() && first.week() == second.week()
            }
        }
    }
}

/// Records when the user was last active and carries their visit streaks forward, before the
/// handler so the page is drawn with the day the user is on: `App\Http\Middleware\TrackLastActiveAt`.
///
/// A run that reaches a new length awards its visit medal on the spot, so the page is drawn with it
/// (`Awarder::awardVisitRuns`).
#[middleware]
pub async fn track_last_active_at(mut request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(mut user) = current_user(&request).await? {
        track(&mut user).await?;
        request.extensions_mut().insert(user);
    }

    Ok(next.run(request).await)
}

async fn track(user: &mut User) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let last_active_at = user.last_active_at;
    let timezone = timezone_of(user);
    let new_utc_day = last_active_at.is_none_or(|last| utc_date(last) != utc_date(now));

    if let Some(last) = last_active_at
        && !new_utc_day
        && Span::Day.holds_both(last, now, &timezone)
        && last > now - SignedDuration::from_secs(THROTTLE_SECONDS)
    {
        return Ok(());
    }

    let runs_before = (user.longest_visit_streak, user.longest_visit_week_streak);
    let visit_streak = streak(user.visit_streak, last_active_at, now, Span::Day, &timezone);
    let visit_week_streak = streak(user.visit_week_streak, last_active_at, now, Span::Week, &timezone);

    update!(user {
        visit_streak: visit_streak,
        longest_visit_streak: user.longest_visit_streak.max(visit_streak),
        visit_week_streak: visit_week_streak,
        longest_visit_week_streak: user.longest_visit_week_streak.max(visit_week_streak),
        last_active_at: Some(now),
    })
    .quietly()
    .await?;

    if new_utc_day {
        UserActiveDay::record(user).await?;
    }

    if (user.longest_visit_streak, user.longest_visit_week_streak) != runs_before {
        award(user).await;
    }

    Ok(())
}

/// The visit medal a run just reached, settled now rather than overnight. A user still onboarding
/// is left to the sweep, and a failure never costs the page: the sweep finds the medal tonight.
async fn award(user: &mut User) {
    if user.onboarded_at.is_none() {
        return;
    }

    if let Err(error) = awarder::award_visit_runs(user).await {
        tracing::error!(user = %user.id, %error, "awarding visit medals failed");
    }
}

/// One more when the span before this one counted, one when the run is broken or never started.
fn streak(current: u16, last_active_at: Option<Timestamp>, now: Timestamp, span: Span, timezone: &tz::TimeZone) -> u16 {
    let Some(last) = last_active_at else {
        return 1;
    };

    if span.holds_both(last, now, timezone) {
        current.max(1)
    } else if span.holds_both(last, now - span.length(), timezone) {
        current.saturating_add(1)
    } else {
        1
    }
}

/// Where the user lives, for their days and weeks: UTC when they never said or it's unknown.
fn timezone_of(user: &User) -> tz::TimeZone {
    user.timezone
        .as_deref()
        .and_then(|timezone| tz::TimeZone::get(timezone).ok())
        .unwrap_or(tz::TimeZone::UTC)
}

fn utc_date(instant: Timestamp) -> civil::Date {
    instant.to_zoned_datetime(tz::TimeZone::UTC).date()
}
