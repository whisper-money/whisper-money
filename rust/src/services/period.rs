//! `App\Services\PeriodComparator`: the `from`/`to` range an analytics endpoint reports on, and the
//! period it is compared against.

use laravel::db::Condition;
use laravel::time::civil::{Date, DateTime, Time};
use laravel::time::{SignedDuration, ToSpan};

use crate::models::Transaction;
use crate::support::dates::{end_of_day, months_between};
use crate::support::php_time::Moment;

/// Both bounds as wall times, in the app's timezone (UTC) unless the text they were read from names
/// another. A plain day is its midnight, as `Carbon::parse('Y-m-d')` reads it;
/// [`previous`](Self::previous) can end a period on the last microsecond of a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub from: DateTime,
    pub to: DateTime,
    /// Seconds east of UTC of each bound's clock.
    offsets: (i64, i64),
}

const DAY: i64 = 86_400;

impl Period {
    /// `fromRequest()`.
    #[must_use]
    pub fn new(from: Date, to: Date) -> Self {
        Self::at(from.to_datetime(Time::midnight()), to.to_datetime(Time::midnight()))
    }

    /// From one wall time of the app's timezone to another.
    #[must_use]
    pub const fn at(from: DateTime, to: DateTime) -> Self {
        Self {
            from,
            to,
            offsets: (0, 0),
        }
    }

    /// The same from two points in time, which may carry a time of day. `None` for a year no date
    /// holds.
    #[must_use]
    pub fn between(from: &Moment, to: &Moment) -> Option<Self> {
        Some(Self {
            from: from.wall()?,
            to: to.wall()?,
            offsets: (from.offset, to.offset),
        })
    }

    /// The first and last day whose transactions are in the period. PHP compares a transaction's day,
    /// a midnight, with the bounds as they are, so a period that starts later in a day leaves that day
    /// out.
    #[must_use]
    pub fn transaction_days(self) -> (Date, Date) {
        let day = self.from.date();
        // The query carries no fraction of a second.
        let starts_late = self.from >= day.at(0, 0, 1, 0);

        (
            if starts_late { day.saturating_add(1.day()) } else { day },
            self.to.date(),
        )
    }

    /// The transactions dated in the period.
    #[must_use]
    pub fn transactions(self) -> Condition {
        let (first, last) = self.transaction_days();

        Transaction::transaction_date.between(first, last)
    }

    /// Seconds east of UTC of `from`'s clock.
    #[must_use]
    pub const fn offset(self) -> i64 {
        self.offsets.0
    }

    /// Seconds `from`'s clock is ahead of `to`'s: 0 unless they name different timezones.
    #[must_use]
    pub const fn ahead(self) -> i64 {
        self.offsets.0 - self.offsets.1
    }

    /// Both ends counted, as many days as from one bound's day to the other's (`days()`).
    #[must_use]
    pub fn days(self) -> i64 {
        let midnights = i64::from((self.to.date() - self.from.date()).get_days()) * DAY + self.ahead();

        midnights / DAY + 1
    }

    /// The last day reached going a day at a time from `from`, at its time of day.
    #[must_use]
    pub fn last_whole_day(self) -> Date {
        self.from
            .date()
            .saturating_add(self.elapsed().as_secs().div_euclid(DAY).days())
    }

    /// The time from one bound to the other, negative in a range given backwards.
    fn elapsed(self) -> SignedDuration {
        self.to.duration_since(self.from) + SignedDuration::from_secs(self.ahead())
    }

    /// The period just before this one: as many whole months when this one runs from a 1st to a
    /// last day of a month, otherwise as many days.
    #[must_use]
    pub fn previous(self) -> Self {
        let (from, to) = (self.from.date(), self.to.date());

        if from.day() == 1 && to == to.last_of_month() {
            // `diffInMonths` counts a part of a month too, and adding or subtracting months drops it
            // once rounded to a millionth, about a second. So near to a whole month, how long that one
            // is makes no difference.
            let whole = months_between(from, to.tomorrow().unwrap_or(to));
            let past_midnight = self.elapsed() - from.at(0, 0, 0, 0).duration_until(to.at(0, 0, 0, 0));
            let months = f64::from(whole) + past_midnight.as_secs_f64() / (30 * DAY) as f64;
            let months = (months * 1e6).round() / 1e6;
            let previous_from = from.saturating_sub(truncated(months).months());
            let previous_to = previous_from
                .saturating_add(truncated(months - 1.0).months())
                .last_of_month();

            return Self::at(previous_from.to_datetime(self.from.time()), end_of_day(previous_to));
        }

        // Carbon 3's `diffInDays` is signed, and counts parts of a day: a range given backwards moves
        // forward.
        Self::at(
            self.from.saturating_sub(self.elapsed()).saturating_sub(1.day()),
            self.from.saturating_sub(1.day()),
        )
    }
}

#[allow(clippy::cast_possible_truncation, reason = "the months between two dates fit an i32")]
fn truncated(months: f64) -> i32 {
    months.trunc() as i32
}

#[cfg(test)]
mod tests {
    use laravel::time::Timestamp;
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

    /// As Carbon answers for the same bounds.
    #[test]
    fn a_range_with_times_of_day_is_compared_with_as_much_time_before() {
        let moment =
            |text: &str| crate::support::php_time::carbon_parse(text, Timestamp::UNIX_EPOCH).expect("a moment");
        for (from, to, previous_from, previous_to) in [
            (
                "2026-03-10 18:30",
                "2026-03-19",
                "2026-03-01T13:00:00",
                "2026-03-09T18:30:00",
            ),
            (
                "2026-03-10",
                "2026-03-19 18:30",
                "2026-02-27T05:30:00",
                "2026-03-09T00:00:00",
            ),
            (
                "2026-03-19 18:00",
                "2026-03-10",
                "2026-03-28T12:00:00",
                "2026-03-18T18:00:00",
            ),
            (
                "2026-03-10",
                "2026-03-19T23:30:00-05:00",
                "2026-02-26T19:30:00",
                "2026-03-09T00:00:00",
            ),
            // Whole months, but for the part of one that is missing.
            (
                "2026-03-01 18:30",
                "2026-03-31",
                "2026-03-01T18:30:00",
                "2026-03-31T23:59:59.999999",
            ),
            (
                "2026-03-01 00:00:01",
                "2026-03-31",
                "2026-02-01T00:00:01",
                "2026-02-28T23:59:59.999999",
            ),
            (
                "2026-04-01 06:00",
                "2026-06-30 05:00",
                "2026-02-01T06:00:00",
                "2026-03-31T23:59:59.999999",
            ),
            (
                "2026-03-01 18:30",
                "2026-02-28 01:00",
                "2026-03-01T18:30:00",
                "2026-02-28T23:59:59.999999",
            ),
        ] {
            let previous = Period::between(&moment(from), &moment(to))
                .expect("a period")
                .previous();

            assert_eq!(previous.from.to_string(), previous_from, "{from} to {to}");
            assert_eq!(previous.to.to_string(), previous_to, "{from} to {to}");
        }
    }
}
