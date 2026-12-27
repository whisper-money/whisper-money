//! `App\Services\BudgetPeriodService`: the windows a budget's periods cover, opening the next or
//! the previous one, and closing one that ended, which rolls its leftover into its successor.
//!
//! Dates follow Carbon's arithmetic, overflow included, because the windows already stored were
//! computed that way: a monthly budget anchored past the 28th overflows into the next month
//! going forward (`addMonth`) and doesn't going back (`subMonthNoOverflow`).

use laravel::model::{create, update};
use laravel::time::ToSpan;
use laravel::time::civil::{Date, date};

use crate::enums::{BudgetPeriodType, RolloverType};
use crate::models::{Budget, BudgetPeriod};
use crate::support::dates::add_months_overflowing;

/// Opens the period of `budget` covering `start_date`, or the one after its latest period when
/// it's left out, with `allocated_amount` (by default the latest period's, or 0). Idempotent on
/// `(budget_id, start_date)`: the period already starting that day comes back untouched.
/// `generatePeriod()`.
///
/// # Errors
///
/// Fails when the periods or the owner can't be read, or the period can't be written.
pub async fn generate_period(
    budget: &mut Budget,
    allocated_amount: Option<i64>,
    start_date: Option<Date>,
    process_historical: bool,
) -> laravel::Result<BudgetPeriod> {
    let latest = latest_period(budget).await?;
    let reference = match (start_date, &latest) {
        (Some(day), _) => day,
        (None, Some(latest)) => latest.end_date.tomorrow()?,
        (None, None) => {
            budget.load_missing(Budget::user).await?;
            budget.owner_today()
        }
    };
    let (start_date, end_date) = period_dates(budget, reference);
    let allocated_amount = allocated_amount.unwrap_or_else(|| latest.map_or(0, |period| period.allocated_amount));

    BudgetPeriod::first_or_create(
        BudgetPeriod::budget_id.eq(budget.id) & BudgetPeriod::start_date.eq(start_date),
        create!(BudgetPeriod {
            end_date,
            allocated_amount,
            carried_over_amount: 0,
            processing_historical: process_historical,
            ..
        }),
    )
    .await
}

/// Opens the period right before `period`, with its limit unless `allocated_amount` is given:
/// `generatePreviousPeriod()`.
///
/// # Errors
///
/// As [`generate_period`].
pub async fn generate_previous_period(
    budget: &mut Budget,
    period: &BudgetPeriod,
    allocated_amount: Option<i64>,
    process_historical: bool,
) -> laravel::Result<BudgetPeriod> {
    let reference = one_period_earlier(budget.period_type, period.start_date);

    generate_period(
        budget,
        Some(allocated_amount.unwrap_or(period.allocated_amount)),
        Some(reference),
        process_historical,
    )
    .await
}

/// Rolls what is left of an ended period into the one that follows it, opening that one when
/// there is none: `closePeriod()`. Looking the successor up is what makes closing twice harmless.
///
/// # Errors
///
/// Fails when the periods or their spending can't be read, or the successor can't be written.
pub async fn close_period(budget: &mut Budget, period: &BudgetPeriod) -> laravel::Result<()> {
    let carried_over_amount = if budget.rollover_type == RolloverType::CarryOver {
        period.remaining_amount().await?.max(0)
    } else {
        0
    };

    let mut next = match budget.period_following(period).await? {
        Some(next) => next,
        None => {
            let reference = period.end_date.tomorrow()?;
            generate_period(budget, Some(period.allocated_amount), Some(reference), false).await?
        }
    };

    update!(next { carried_over_amount }).await?;

    Ok(())
}

/// The first and last day of the budget's period covering `reference`: `calculatePeriodDates()`.
#[must_use]
pub fn period_dates(budget: &Budget, reference: Date) -> (Date, Date) {
    window(budget.period_type, budget.period_start_day, reference)
}

fn window(period_type: BudgetPeriodType, start_day: Option<i32>, reference: Date) -> (Date, Date) {
    match period_type {
        BudgetPeriodType::Monthly => {
            let mut start = carbon_day(reference, start_day_of_month(start_day));
            if start > reference {
                start = add_months_overflowing(start, -1);
            }
            (start, day_before(add_months_overflowing(start, 1)))
        }
        BudgetPeriodType::Weekly => {
            let start = rewind_to_day_of_week(reference, start_day);
            (start, day_before(start.saturating_add(1.week())))
        }
        BudgetPeriodType::Biweekly => {
            let start = rewind_to_day_of_week(reference, start_day);
            (start, day_before(start.saturating_add(2.weeks())))
        }
        BudgetPeriodType::Yearly => {
            let start = date(reference.year(), 1, 1);
            (start, day_before(add_months_overflowing(start, 12)))
        }
        BudgetPeriodType::Quarterly => {
            let start = date(reference.year(), (reference.month() - 1) / 3 * 3 + 1, 1);
            (start, day_before(add_months_overflowing(start, 3)))
        }
    }
}

/// One period back from `start`. Monthly and quarterly don't overflow going back, unlike going
/// forward: stepping back from 29 March with an overflowing month lands inside the current
/// window. Yearly keeps Carbon's overflowing `subYear`.
fn one_period_earlier(period_type: BudgetPeriodType, start: Date) -> Date {
    match period_type {
        BudgetPeriodType::Weekly => start.saturating_sub(1.week()),
        BudgetPeriodType::Biweekly => start.saturating_sub(2.weeks()),
        BudgetPeriodType::Yearly => add_months_overflowing(start, -12),
        BudgetPeriodType::Quarterly => start.saturating_sub(3.months()),
        BudgetPeriodType::Monthly => start.saturating_sub(1.month()),
    }
}

/// The start day as a day of the month, at least 1: a monthly budget stored with day 0 would
/// otherwise resolve to the previous month's last day forever. No ceiling, as in PHP.
fn start_day_of_month(start_day: Option<i32>) -> i32 {
    start_day.unwrap_or(0).max(1)
}

/// Carbon's `day($day)`: the day of `reference`'s month, overflowing into the next month when
/// the month is shorter.
fn carbon_day(reference: Date, day: i32) -> Date {
    reference.first_of_month().saturating_add(i64::from(day - 1).days())
}

/// The most recent `day_of_week` (0 Sunday) on or before `day`, taken modulo 7 as a monthly
/// start day may be stored there.
fn rewind_to_day_of_week(day: Date, day_of_week: Option<i32>) -> Date {
    let target = i64::from(day_of_week.unwrap_or(0).rem_euclid(7));
    let weekday = i64::from(day.weekday().to_sunday_zero_offset());

    day.saturating_sub((weekday - target).rem_euclid(7).days())
}

fn day_before(day: Date) -> Date {
    day.saturating_sub(1.day())
}

async fn latest_period(budget: &Budget) -> laravel::Result<Option<BudgetPeriod>> {
    budget.periods().order_by(BudgetPeriod::end_date.desc()).first().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monthly_window_past_the_end_of_a_short_month_overflows_as_carbon_does() {
        assert_eq!(
            window(BudgetPeriodType::Monthly, Some(31), date(2026, 3, 15)),
            (date(2026, 3, 3), date(2026, 4, 2))
        );
        assert_eq!(
            window(BudgetPeriodType::Monthly, Some(30), date(2026, 2, 1)),
            (date(2026, 2, 2), date(2026, 3, 1))
        );
        assert_eq!(
            window(BudgetPeriodType::Monthly, Some(0), date(2026, 3, 15)),
            (date(2026, 3, 1), date(2026, 3, 31))
        );
    }

    #[test]
    fn a_weekly_window_rewinds_to_its_weekday() {
        assert_eq!(
            window(BudgetPeriodType::Biweekly, Some(0), date(2026, 8, 20)),
            (date(2026, 8, 16), date(2026, 8, 29))
        );
        assert_eq!(
            window(BudgetPeriodType::Weekly, Some(8), date(2026, 8, 20)),
            (date(2026, 8, 17), date(2026, 8, 23))
        );
    }

    #[test]
    fn stepping_back_a_month_does_not_overflow() {
        assert_eq!(
            one_period_earlier(BudgetPeriodType::Monthly, date(2026, 3, 29)),
            date(2026, 2, 28)
        );
        assert_eq!(
            one_period_earlier(BudgetPeriodType::Yearly, date(2028, 2, 29)),
            date(2027, 3, 1)
        );
    }
}
