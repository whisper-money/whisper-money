//! `LoanBalanceGeneratorService` and `RealEstateBalanceGeneratorService`, which are the same
//! interpolation: what a loan was taken out for or a property bought for, on the day it happened,
//! drawn as a straight line to what it is worth today.

use laravel::model::row;
use laravel::prelude::*;
use laravel::time::civil::Date;

use crate::models::{Account, AccountBalance};
use crate::support::dates::add_months_overflowing;
use crate::support::date_parsing::Moment;

/// Rows upserted per statement: an old start date gives a long monthly series.
const UPSERT_CHUNK_SIZE: usize = 500;

/// The straight line a balance history is drawn along, from `start_amount` at `start` to
/// `current_amount` on the owner's today.
#[derive(Clone, Copy, Debug)]
pub struct BalanceLine {
    /// The Carbon moment the line starts at: a day's midnight in UTC, or the moment a property's
    /// purchase date was read at when it carries a time or an offset.
    pub start: Moment,
    pub start_amount: i64,
    pub current_amount: i64,
}

impl BalanceLine {
    /// A line from midnight (UTC) of `day`, as `Carbon::parse` reads a stored date.
    #[must_use]
    pub fn from_day(day: Date, start_amount: i64, current_amount: i64) -> Self {
        Self {
            start: Moment::midnight(day, 0),
            start_amount,
            current_amount,
        }
    }
}

/// Writes the line's balances at its start, on the 1st of every month after it, and on today,
/// keeping only those from `from` through `to` (the whole line when left out); each is
/// interpolated against the whole line all the same. A balance already on one of those days is
/// overwritten: `generateHistoricalBalances()`. Today is midnight (UTC) of the owner's day, as
/// `localToday()` is.
///
/// # Errors
///
/// Fails when the owner or the balances can't be read or written.
pub async fn generate(
    account: &Account,
    line: BalanceLine,
    from: Option<Moment>,
    to: Option<Moment>,
) -> laravel::Result<()> {
    let today = Moment::midnight(account.owner_today().await?, 0);
    if line.start.instant() > today.instant() {
        return Ok(());
    }

    #[allow(clippy::cast_possible_truncation, reason = "PHP's `(int)` truncates the days")]
    let total_days = line.start.days_until(&today) as i64;
    if total_days == 0 {
        return upsert(account, &[(day_of(&today)?, line.current_amount)]).await;
    }

    let points = points_between(line.start, today, from.unwrap_or(line.start), to.unwrap_or(today));
    let mut balances = Vec::with_capacity(points.len());
    for point in points {
        balances.push((
            day_of(&point)?,
            interpolate(line, line.start.days_until(&point), total_days),
        ));
    }

    for chunk in balances.chunks(UPSERT_CHUNK_SIZE) {
        upsert(account, chunk).await?;
    }

    Ok(())
}

/// The day a balance at `point` is written on: `toDateString()` where it is.
fn day_of(point: &Moment) -> laravel::Result<Date> {
    point.date().or_abort(500)
}

/// The start, the 1st of each month after it (at midnight where the start is) until today, and
/// today, within `range_start` through `range_end`. The month after the start is reached with
/// Carbon's overflowing `addMonth`, so a start on 30 January skips February.
fn points_between(start: Moment, today: Moment, range_start: Moment, range_end: Moment) -> Vec<Moment> {
    let in_range = |point: &Moment| point.instant() >= range_start.instant() && point.instant() <= range_end.instant();
    let same_day = |point: &Moment, other: &Moment| point.date_string() == other.date_string();
    let mut points = Vec::new();

    if in_range(&start) {
        points.push(start);
    }

    let Some(start_day) = start.date() else {
        return points;
    };
    let mut first_of_month = Moment::midnight(add_months_overflowing(start_day, 1).first_of_month(), start.offset);
    while first_of_month.instant() <= today.instant() {
        if in_range(&first_of_month) && !same_day(&first_of_month, &today) {
            points.push(first_of_month);
        }
        let Some(day) = first_of_month.date() else {
            break;
        };
        first_of_month = Moment::midnight(add_months_overflowing(day, 1), start.offset);
    }

    if !same_day(&start, &today) && in_range(&today) {
        points.push(today);
    }

    points
}

/// PHP's `(int) round($start + ($current - $start) * ($elapsed / $total))`, in the same float
/// operations so it rounds the same.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "PHP computes the balance in floats too"
)]
fn interpolate(line: BalanceLine, elapsed_days: f64, total_days: i64) -> i64 {
    let ratio = elapsed_days / total_days as f64;

    (line.start_amount as f64 + (line.current_amount - line.start_amount) as f64 * ratio).round() as i64
}

async fn upsert(account: &Account, balances: &[(Date, i64)]) -> laravel::Result<()> {
    let rows = balances.iter().map(|(date, balance)| {
        row!(AccountBalance {
            account_id: account.id,
            balance_date: *date,
            balance: *balance,
        })
    });

    AccountBalance::upsert(
        rows,
        (AccountBalance::account_id, AccountBalance::balance_date),
        (AccountBalance::balance,),
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    fn dates_between(start: Date, today: Date, range_start: Date, range_end: Date) -> Vec<Date> {
        let at = |day| Moment::midnight(day, 0);

        points_between(at(start), at(today), at(range_start), at(range_end))
            .iter()
            .map(|point| point.date().unwrap())
            .collect()
    }

    #[test]
    fn the_dates_run_from_the_start_through_the_firsts_of_the_month_to_today() {
        let dates = dates_between(
            date(2025, 11, 20),
            date(2026, 2, 10),
            date(2025, 11, 20),
            date(2026, 2, 10),
        );

        assert_eq!(
            dates,
            [
                date(2025, 11, 20),
                date(2025, 12, 1),
                date(2026, 1, 1),
                date(2026, 2, 1),
                date(2026, 2, 10)
            ]
        );
    }

    #[test]
    fn a_start_late_in_january_skips_february() {
        let dates = dates_between(date(2025, 1, 30), date(2025, 4, 5), date(2025, 1, 1), date(2025, 4, 5));

        assert_eq!(
            dates,
            [date(2025, 1, 30), date(2025, 3, 1), date(2025, 4, 1), date(2025, 4, 5)]
        );
    }

    #[test]
    fn today_on_the_first_of_the_month_is_written_once() {
        let dates = dates_between(
            date(2025, 12, 15),
            date(2026, 1, 1),
            date(2025, 12, 15),
            date(2026, 1, 1),
        );

        assert_eq!(dates, [date(2025, 12, 15), date(2026, 1, 1)]);
    }

    #[test]
    fn a_day_is_counted_with_its_fraction_as_carbon_does() {
        let start = Moment {
            hour: 10,
            ..Moment::midnight(date(2026, 3, 4), 0)
        };
        let zoned = Moment {
            hour: 23,
            minute: 30,
            ..Moment::midnight(date(2026, 3, 4), -5 * 3600)
        };

        assert_eq!(
            start.days_until(&Moment::midnight(date(2026, 3, 6), 0)),
            1.583_333_333_333_333_3
        );
        assert_eq!(
            Moment::midnight(date(2026, 3, 6), 0).days_until(&start),
            -1.583_333_333_333_333_3
        );
        assert_eq!(zoned.days_until(&Moment::midnight(date(2026, 3, 6), 0)), 0.8125);
    }

    #[test]
    fn the_balance_is_interpolated_and_rounded_half_away_from_zero() {
        let line = BalanceLine::from_day(date(2025, 1, 1), 100, 0);

        assert_eq!(interpolate(line, 1.0, 2), 50);
        assert_eq!(interpolate(line, 1.0, 8), 88);
        assert_eq!(interpolate(line, 3.0, 3), 0);
    }
}
