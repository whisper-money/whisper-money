use laravel::db::{self, values};
use laravel::http::{Next, middleware};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::{SignedDuration, Timestamp, ZonedDateTime, civil, tz};

use crate::http::current_user;
use crate::models::User;

/// How long a write holds: within the same day, the next one waits this many seconds.
const THROTTLE_SECONDS: i64 = 300;

#[derive(Clone, Copy)]
enum Span {
    Day,
    Week,
}

/// Records when the user was last active and carries their visit streaks forward, before the
/// handler so the page is drawn with the day the user is on: `App\Http\Middleware\TrackLastActiveAt`.
///
/// A run that reaches a new length doesn't award its visit medal on the spot yet
/// (`Awarder::awardVisitRuns`), which waits for the achievements port.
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
    let new_utc_day = last_active_at.is_none_or(|last| utc_date(last) != utc_date(now));

    if let Some(last) = last_active_at
        && !new_utc_day
        && same_span(user, last, now, Span::Day)
        && last > now - SignedDuration::from_secs(THROTTLE_SECONDS)
    {
        return Ok(());
    }

    let visit_streak = streak(user, last_active_at, now, Span::Day, user.visit_streak);
    let visit_week_streak = streak(user, last_active_at, now, Span::Week, user.visit_week_streak);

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
        db::table("user_active_days")
            .insert_or_ignore([values! { user_id: user.id, date: utc_date(now) }])
            .await?;
    }

    Ok(())
}

/// One more when the span before this one counted, one when the run is broken or never started.
fn streak(user: &User, last_active_at: Option<Timestamp>, now: Timestamp, span: Span, current: u16) -> u16 {
    let Some(last) = last_active_at else {
        return 1;
    };

    if same_span(user, last, now, span) {
        return current.max(1);
    }

    let previous = now
        - SignedDuration::from_hours(match span {
            Span::Day => 24,
            Span::Week => 24 * 7,
        });

    if same_span(user, last, previous, span) {
        current.saturating_add(1)
    } else {
        1
    }
}

/// Whether two instants fall in the same day, or ISO week, where the user lives.
fn same_span(user: &User, first: Timestamp, second: Timestamp, span: Span) -> bool {
    let (first, second) = (local(user, first), local(user, second));

    match span {
        Span::Day => first.date() == second.date(),
        Span::Week => {
            let (first, second) = (first.date().iso_week_date(), second.date().iso_week_date());

            first.year() == second.year() && first.week() == second.week()
        }
    }
}

fn local(user: &User, instant: Timestamp) -> ZonedDateTime {
    user.timezone
        .as_deref()
        .and_then(|timezone| instant.in_tz(timezone).ok())
        .unwrap_or_else(|| instant.to_zoned_datetime(tz::TimeZone::UTC))
}

fn utc_date(instant: Timestamp) -> civil::Date {
    instant.to_zoned_datetime(tz::TimeZone::UTC).date()
}
