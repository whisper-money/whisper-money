//! `App\Services\PeriodComparator`: the `from`/`to` range an analytics endpoint reports on, and the
//! period it is compared against.

use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime};

use crate::support::dates::{end_of_day, months_between};

/// Both bounds as wall times in the app's timezone (UTC). A bound read from a request is the
/// day's midnight, as `Carbon::parse('Y-m-d')` reads it; [`previous`](Self::previous) can end a
/// period on the last microsecond of a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub from: DateTime,
    pub to: DateTime,
}

impl Period {
    /// `fromRequest()`.
    #[must_use]
    pub fn new(from: Date, to: Date) -> Self {
        Self {
            from: from.to_datetime(laravel::time::civil::Time::midnight()),
            to: to.to_datetime(laravel::time::civil::Time::midnight()),
        }
    }

    /// The period just before this one: as many whole months when this one runs from a 1st to a
    /// last day of a month, otherwise as many days.
    #[must_use]
    pub fn previous(self) -> Self {
        let (from, to) = (self.from.date(), self.to.date());

        if from.day() == 1 && to == to.last_of_month() {
            let months = months_between(from, to.tomorrow().unwrap_or(to));
            let previous_from = from.saturating_sub(months.months());
            let previous_to = previous_from.saturating_add((months - 1).months()).last_of_month();

            return Self {
                from: previous_from.to_datetime(self.from.time()),
                to: end_of_day(previous_to),
            };
        }

        // Carbon 3's `diffInDays` is signed: a range given backwards counts negative days.
        let days = i64::from((to - from).get_days()) + 1;

        Self {
            from: self.from.saturating_sub(days.days()),
            to: self.from.saturating_sub(1.day()),
        }
    }
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    #[test]
    fn a_range_of_whole_months_is_compared_with_as_many_months_before() {
        let previous = Period::new(date(2026, 3, 1), date(2026, 3, 31)).previous();

        assert_eq!(previous.from, date(2026, 2, 1).at(0, 0, 0, 0));
        assert_eq!(previous.to, end_of_day(date(2026, 2, 28)));

        let quarter = Period::new(date(2026, 4, 1), date(2026, 6, 30)).previous();
        assert_eq!(quarter.from, date(2026, 1, 1).at(0, 0, 0, 0));
        assert_eq!(quarter.to, end_of_day(date(2026, 3, 31)));
    }

    #[test]
    fn any_other_range_is_compared_with_as_many_days_before() {
        let previous = Period::new(date(2026, 3, 10), date(2026, 3, 19)).previous();

        assert_eq!(previous.from, date(2026, 2, 28).at(0, 0, 0, 0));
        assert_eq!(previous.to, date(2026, 3, 9).at(0, 0, 0, 0));
    }

    #[test]
    fn a_backwards_range_counts_negative_days() {
        let previous = Period::new(date(2026, 3, 10), date(2026, 3, 1)).previous();

        assert_eq!(previous.from, date(2026, 3, 18).at(0, 0, 0, 0));
        assert_eq!(previous.to, date(2026, 3, 9).at(0, 0, 0, 0));
    }
}
