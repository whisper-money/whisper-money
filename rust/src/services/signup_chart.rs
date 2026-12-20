//! `App\Services\Admin\SignupChart`: the admin page's chart. Sign-ups per bucket of a calendar
//! period, and how many users were active in the 30 days up to the end of each bucket, next to the
//! same figures for the period before it. Days are UTC, like the activity log. A month or a
//! quarter is drawn by day, a year by ISO week (Monday to Sunday, clipped to the year).

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, AssertSqlSafe, col};
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::{Date, Time};
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::support::dates::utc;
use crate::support::period_selection::{PeriodSelection, PeriodType};

const ACTIVE_WINDOW_DAYS: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bucket {
    start: Date,
    end: Date,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Span {
    Current(usize),
    Previous(usize),
    Total,
    PreviousTotal,
}

#[derive(Clone, Copy, Debug, Default)]
struct Figures {
    signups: i64,
    active_users: i64,
}

/// Every bucket of the period: the ones after today are there with null figures, so the axis spans
/// the whole period. Each carries the bucket at the same index of the previous period, null past
/// that period's end.
///
/// # Errors
///
/// Fails when a query fails.
pub async fn signup_chart(selection: &PeriodSelection) -> laravel::Result<Value> {
    let today = laravel::now().with_time_zone(TimeZone::UTC).date();
    let start = selection.start(today);
    let end = selection.end(start);
    let previous_start = selection.previous(start);
    let previous_end = start.yesterday()?;
    let weekly = selection.period_type == PeriodType::Year;

    let current = buckets(start, end, weekly);
    let previous = buckets(previous_start, previous_end, weekly);
    let in_progress = start <= today && end > today;

    let mut spans = Vec::with_capacity(current.len() + previous.len() + 2);
    spans.extend(keyed(Span::Previous, &previous));
    spans.extend(keyed(Span::Current, &current));
    spans.push((Span::Total, Bucket { start, end }));
    spans.push((
        Span::PreviousTotal,
        Bucket {
            start: previous_start,
            end: previous_total_end(start, previous_start, previous_end, today, in_progress)?,
        },
    ));
    let figures = figures_per_span(&spans, today).await?;
    let figure = |span: Span| figures.get(&span).copied().unwrap_or_default();

    let points = current
        .iter()
        .enumerate()
        .map(|(index, bucket)| {
            let mut point = side(*bucket, figures.get(&Span::Current(index)));
            point["previous"] = previous.get(index).map_or(Value::Null, |previous| {
                side(*previous, figures.get(&Span::Previous(index)))
            });
            point
        })
        .collect::<Vec<_>>();

    Ok(json!({
        "period_type": selection.period_type.as_str(),
        "period": selection.param(start),
        "previous_period": selection.param(previous_start),
        "bucket": if weekly { "week" } else { "day" },
        "points": points,
        "summary": {
            "signups": figure(Span::Total).signups,
            "active_users": figure(Span::Total).active_users,
            "previous_signups": figure(Span::PreviousTotal).signups,
            "previous_active_users": figure(Span::PreviousTotal).active_users,
            "in_progress": in_progress,
            "as_of": (start <= today).then(|| day_string(end.min(today))),
        },
    }))
}

/// Where the previous total stops. While the period is in progress the previous one is cut at the
/// same number of days, so a half-gone month is not set against a whole one, nor a week of three
/// days against one of seven.
fn previous_total_end(
    start: Date,
    previous_start: Date,
    previous_end: Date,
    today: Date,
    in_progress: bool,
) -> laravel::Result<Date> {
    if !in_progress {
        return Ok(previous_end);
    }

    let days_in = start.until(today)?.get_days();

    Ok(previous_start.checked_add(days_in.days())?.min(previous_end))
}

fn keyed(span: fn(usize) -> Span, buckets: &[Bucket]) -> impl Iterator<Item = (Span, Bucket)> + '_ {
    buckets
        .iter()
        .enumerate()
        .map(move |(index, bucket)| (span(index), *bucket))
}

fn buckets(start: Date, end: Date, weekly: bool) -> Vec<Bucket> {
    let mut buckets = Vec::new();
    let mut day = start;

    while day <= end {
        let bucket_end = if weekly {
            let to_sunday = 6 - i64::from(day.weekday().to_monday_zero_offset());
            day.checked_add(to_sunday.days()).unwrap_or(end).min(end)
        } else {
            day
        };
        buckets.push(Bucket {
            start: day,
            end: bucket_end,
        });
        let Ok(next) = bucket_end.tomorrow() else { break };
        day = next;
    }

    buckets
}

fn side(bucket: Bucket, figures: Option<&Figures>) -> Value {
    json!({
        "start": day_string(bucket.start),
        "end": day_string(bucket.end),
        "signups": figures.map(|figures| figures.signups),
        "active_users": figures.map(|figures| figures.active_users),
    })
}

/// Each span's sign-ups up to its end, and the users active in the 30 days up to its end, both
/// capped at today. A span that starts after today has no figures and is left out, and with none
/// left no query runs.
async fn figures_per_span(spans: &[(Span, Bucket)], today: Date) -> laravel::Result<HashMap<Span, Figures>> {
    let started = spans
        .iter()
        .filter(|(_, bucket)| bucket.start <= today)
        .map(|(span, bucket)| {
            (
                *span,
                Bucket {
                    start: bucket.start,
                    end: bucket.end.min(today),
                },
            )
        })
        .collect::<Vec<_>>();
    let (Some(from), Some(to)) = (
        started.iter().map(|(_, bucket)| bucket.start).min(),
        started.iter().map(|(_, bucket)| bucket.end).max(),
    ) else {
        return Ok(HashMap::new());
    };

    let signups = signups_by_day(from, to).await?;
    let ends = started.iter().map(|(_, bucket)| bucket.end).collect::<Vec<_>>();
    let active_users = active_users_by_day(&ends).await?;

    Ok(started
        .iter()
        .zip(active_users)
        .map(|((span, bucket), active_users)| {
            let signups = signups.range(bucket.start..=bucket.end).map(|(_, total)| total).sum();
            (*span, Figures { signups, active_users })
        })
        .collect())
}

/// Sign-ups per UTC day from `from` to `to`, both included. Deleted users are left out, as
/// `User::query()` leaves them out. A table query rather than the model's, which can't select a
/// grouped day.
async fn signups_by_day(from: Date, to: Date) -> laravel::Result<BTreeMap<Date, i64>> {
    let days = db::table("users")
        .filter(
            User::not_deleted()
                & col("created_at").ge(day_start(from))
                & col("created_at").lt(day_start(to.tomorrow()?)),
        )
        .select((
            db::raw!("date(created_at)").alias("day"),
            db::raw!("count(*)").alias("total"),
        ))
        .group_by(["day"])
        .get::<(Date, i64)>()
        .await?;

    Ok(days.into_iter().collect())
}

fn day_start(day: Date) -> Timestamp {
    utc(day.to_datetime(Time::midnight()))
}

/// Distinct users per trailing 30-day window ending on each day, every day in one scan of the log.
async fn active_users_by_day(days: &[Date]) -> laravel::Result<Vec<i64>> {
    let (Some(first), Some(last)) = (days.iter().min(), days.iter().max()) else {
        return Ok(Vec::new());
    };

    let mut columns = Vec::with_capacity(days.len());
    let mut bindings = Vec::with_capacity(days.len() * 2 + 2);
    for (index, day) in days.iter().enumerate() {
        columns.push(format!(
            "count(distinct case when date between ? and ? then user_id end) as d{index}"
        ));
        bindings.extend([window_start(*day)?, *day]);
    }
    bindings.extend([window_start(*first)?, *last]);

    // Built from the column count alone: every value is bound.
    let sql = format!(
        "select {} from user_active_days where date between ? and ?",
        columns.join(", ")
    );
    let mut query = db::default_connection()?.query(AssertSqlSafe(sql));
    for binding in bindings {
        query = query.bind(binding);
    }
    let row = query
        .select_one()
        .await?
        .ok_or_else(|| laravel::Error::msg("An aggregate always returns a row."))?;

    (0..days.len())
        .map(|index| Ok(row.try_get::<Option<i64>>(format!("d{index}").as_str())?.unwrap_or(0)))
        .collect()
}

fn window_start(day: Date) -> laravel::Result<Date> {
    Ok(day.checked_sub((ACTIVE_WINDOW_DAYS - 1).days())?)
}

fn day_string(day: Date) -> String {
    day.strftime("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn a_year_is_cut_into_iso_weeks_clipped_to_it() {
        let weeks = buckets(day("2026-01-01"), day("2026-12-31"), true);

        assert_eq!(
            weeks[0],
            Bucket {
                start: day("2026-01-01"),
                end: day("2026-01-04")
            }
        );
        assert_eq!(
            weeks[1],
            Bucket {
                start: day("2026-01-05"),
                end: day("2026-01-11")
            }
        );
        assert_eq!(weeks.last().unwrap().end, day("2026-12-31"));
    }

    #[test]
    fn an_in_progress_period_is_set_against_as_many_days_before_it() {
        let end = previous_total_end(
            day("2026-11-01"),
            day("2026-10-01"),
            day("2026-10-31"),
            day("2026-11-27"),
            true,
        );
        assert_eq!(end.unwrap(), day("2026-10-27"));

        // March 30 against a February that has no 30th.
        let end = previous_total_end(
            day("2026-03-01"),
            day("2026-02-01"),
            day("2026-02-28"),
            day("2026-03-30"),
            true,
        );
        assert_eq!(end.unwrap(), day("2026-02-28"));
    }
}
