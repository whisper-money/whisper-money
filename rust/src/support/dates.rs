//! Carbon's date arithmetic where it differs from jiff's.

use laravel::time::ToSpan;
use laravel::time::civil::{Date, date};

/// Carbon's `addMonths` (and `subMonths` with a negative count), which overflows into the next
/// month where jiff clamps: 31 January plus a month is 3 March, and 29 February less twelve
/// months is 1 March.
#[must_use]
pub fn add_months_overflowing(day: Date, months: i32) -> Date {
    let total = i32::from(day.year()) * 12 + i32::from(day.month()) - 1 + months;
    let (year, month) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    #[allow(clippy::cast_possible_truncation, reason = "a calendar year and month")]
    let first = date(year as i16, month as i8, 1);
    let overflow = i32::from(day.day()) - i32::from(first.days_in_month());

    if overflow > 0 {
        first.last_of_month().saturating_add(i64::from(overflow).days())
    } else {
        date(first.year(), first.month(), day.day())
    }
}

/// Whole calendar months from `from`'s month to `to`'s, negative when `to` is earlier: Carbon's
/// `diffInMonths` between two firsts of the month.
#[must_use]
pub fn months_between(from: Date, to: Date) -> i32 {
    (i32::from(to.year()) - i32::from(from.year())) * 12 + i32::from(to.month()) - i32::from(from.month())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_that_is_too_short_overflows_into_the_next() {
        assert_eq!(add_months_overflowing(date(2024, 2, 29), -12), date(2023, 3, 1));
        assert_eq!(add_months_overflowing(date(2024, 1, 31), -12), date(2023, 1, 31));
        assert_eq!(add_months_overflowing(date(2025, 1, 31), 1), date(2025, 3, 3));
        assert_eq!(add_months_overflowing(date(2024, 1, 30), 1), date(2024, 3, 1));
        assert_eq!(add_months_overflowing(date(2024, 12, 15), 1), date(2025, 1, 15));
    }

    #[test]
    fn months_between_counts_calendar_months() {
        assert_eq!(months_between(date(2024, 11, 30), date(2025, 2, 1)), 3);
        assert_eq!(months_between(date(2025, 2, 1), date(2024, 11, 30)), -3);
    }
}
