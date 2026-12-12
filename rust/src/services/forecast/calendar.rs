//! `App\Services\Forecast\ForecastCalendar`: the calendar arithmetic the forecast does on plain
//! days. A month step lands on the anchor's day, or on the month's last day when it is shorter
//! (jiff's `Date` + months clamps the same way).

use std::cmp::Ordering;

use laravel::time::ToSpan;
use laravel::time::civil::Date;

/// The date `months` calendar months after `anchor`, clamped to a short month.
#[must_use]
pub fn add_months(anchor: Date, months: i32) -> Date {
    anchor.saturating_add(months.months())
}

/// The first day of the month `offset` months after the one `date` is in.
#[must_use]
pub fn month_start(date: Date, offset: i32) -> Date {
    add_months(date.first_of_month(), offset)
}

/// The last day a projection of `horizon_months` months from `start` covers: the end of the
/// `horizon_months`-th month, counting the first.
#[must_use]
pub fn horizon_end(start: Date, horizon_months: i32) -> Date {
    month_start(start, horizon_months - 1).last_of_month()
}

/// The first day of a `Y-m` key's month.
///
/// # Panics
///
/// When `key` is not a `Y-m` key.
#[must_use]
pub fn month_from_key(key: &str) -> Date {
    format!("{key}-01").parse().expect("a month key")
}

/// The `Y-m` key of a date.
#[must_use]
pub fn month_key(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

/// The date on day `day` of `date`'s month, clamped to a short month (`onDay()`).
#[must_use]
pub fn on_day(date: Date, day: i8) -> Date {
    let last = date.last_of_month().day();

    Date::new(date.year(), date.month(), day.min(last)).unwrap_or(date)
}

/// The day before `date` (`previousDay()`).
#[must_use]
pub fn previous_day(date: Date) -> Date {
    date.saturating_sub(1.day())
}

/// The day after `date` (`nextDay()`).
#[must_use]
pub fn next_day(date: Date) -> Date {
    date.saturating_add(1.day())
}

/// The first date in `month` from `today` on: today in the current month, else the first of the
/// next time `month` comes (`nextDateIn()`).
#[must_use]
pub fn next_date_in(today: Date, month: i8) -> Date {
    let year = match month.cmp(&today.month()) {
        Ordering::Equal => return today,
        Ordering::Greater => today.year(),
        Ordering::Less => today.year() + 1,
    };

    Date::new(year, month, 1).unwrap_or(today)
}
