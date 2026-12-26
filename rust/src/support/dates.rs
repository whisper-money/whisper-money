//! Carbon's date arithmetic where it differs from jiff's.

use laravel::time::civil::{Date, DateTime, date};
use laravel::time::{Timestamp, ToSpan, tz};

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

/// Carbon's `diffForHumans()`, in English: the largest unit two moments are apart, rounded down. A
/// month is over when [`add_months_overflowing`] says so: from 31 January it is not on 1 March.
#[must_use]
pub fn diff_for_humans(moment: Timestamp, now: Timestamp) -> String {
    let (earlier, later) = (moment.min(now), moment.max(now));
    let civil = |moment: Timestamp| tz::TimeZone::UTC.to_datetime(moment);
    let (from, to) = (civil(earlier), civil(later));
    let mut months = months_between(from.date(), to.date());
    while months > 0 && add_months_overflowing(from.date(), months).to_datetime(from.time()) > to {
        months -= 1;
    }
    let seconds = later.duration_since(earlier).as_secs();
    let (count, unit) = [
        (i64::from(months / 12), "year"),
        (i64::from(months), "month"),
        (seconds / (7 * 86_400), "week"),
        (seconds / 86_400, "day"),
        (seconds / 3_600, "hour"),
        (seconds / 60, "minute"),
    ]
    .into_iter()
    .find(|(count, _)| *count > 0)
    .unwrap_or((seconds, "second"));
    let plural = if count == 1 { "" } else { "s" };
    let side = if moment > now { "from now" } else { "ago" };

    format!("{count} {unit}{plural} {side}")
}

/// Whole calendar months from `from`'s month to `to`'s, negative when `to` is earlier: Carbon's
/// `diffInMonths` between two firsts of the month.
#[must_use]
pub fn months_between(from: Date, to: Date) -> i32 {
    (i32::from(to.year()) - i32::from(from.year())) * 12 + i32::from(to.month()) - i32::from(from.month())
}

/// Carbon's `endOfDay()`: the day's last microsecond.
#[must_use]
pub fn end_of_day(day: Date) -> DateTime {
    day.at(23, 59, 59, 999_999_000)
}

/// The instant a wall time stands for in the app's timezone (UTC, `config/app.php`), where every
/// `Carbon::parse()` of a request's date lands.
#[must_use]
pub fn utc(at: DateTime) -> Timestamp {
    at.to_zoned_datetime(tz::TimeZone::UTC)
        .expect("every UTC wall time exists")
        .timestamp()
}

/// Carbon's `timestamp`: whole seconds since 1970, rounded down before it too.
#[must_use]
pub fn unix_seconds(at: Timestamp) -> i64 {
    floor_seconds(at.as_nanosecond())
}

/// The whole seconds in `nanoseconds`, rounded down.
#[must_use]
pub fn floor_seconds(nanoseconds: i128) -> i64 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the seconds of a calendar year fit an i64"
    )]
    let seconds = nanoseconds.div_euclid(1_000_000_000) as i64;

    seconds
}

/// The day an instant falls on in the app's timezone (UTC): Carbon's `toDateString()` on a stored
/// timestamp.
#[must_use]
pub fn app_date(at: Timestamp) -> Date {
    at.to_zoned_datetime(tz::TimeZone::UTC).date()
}

/// A month as `Y-m`, the key the charts and the loan schedule use.
#[must_use]
pub fn year_month(day: Date) -> String {
    day.strftime("%Y-%m").to_string()
}

/// Every day from `start` to `end`, both included.
#[must_use]
pub fn days_between(start: Date, end: Date) -> Vec<Date> {
    std::iter::successors(Some(start).filter(|day| *day <= end), |day| {
        day.tomorrow().ok().filter(|next| *next <= end)
    })
    .collect()
}

/// The 1st of every month from `start`'s through `end`'s. Stepping is checked: saturating at the
/// last representable day would never get past it.
pub fn month_starts(start: Date, end: Date) -> impl Iterator<Item = Date> {
    let last = end.first_of_month();
    std::iter::successors(
        Some(start.first_of_month()).filter(move |month| *month <= last),
        move |month| month.checked_add(1.month()).ok().filter(|next| *next <= last),
    )
}

/// The last day of every month from `start`'s through `end`'s.
#[must_use]
pub fn month_ends(start: Date, end: Date) -> Vec<Date> {
    month_starts(start, end).map(Date::last_of_month).collect()
}

/// Carbon's `isoFormat('MMMM')` in one of the app's languages: `February`, `febrero`, `février`.
/// Any other language is written in English.
#[must_use]
pub fn month_name(day: Date, language: &str) -> &'static str {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const ES: [&str; 12] = [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ];
    const FR: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];

    in_language(day, language, &EN, &ES, &FR)
}

/// Carbon's `isoFormat('MMM')` in one of the app's languages: `Feb`, `feb.`, `févr.`.
#[must_use]
pub fn short_month_name(day: Date, language: &str) -> &'static str {
    const EN: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const ES: [&str; 12] = [
        "ene.", "feb.", "mar.", "abr.", "may.", "jun.", "jul.", "ago.", "sep.", "oct.", "nov.", "dic.",
    ];
    const FR: [&str; 12] = [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc.",
    ];

    in_language(day, language, &EN, &ES, &FR)
}

/// `isoFormat('MMMM YYYY')`: `February 2026`, `febrero 2026`.
#[must_use]
pub fn month_and_year(day: Date, language: &str) -> String {
    format!("{} {}", month_name(day, language), day.year())
}

/// `isoFormat('LL')`: `December 9, 2026`, `9 de diciembre de 2026`, `9 décembre 2026`.
#[must_use]
pub fn long_date(day: Date, language: &str) -> String {
    let month = month_name(day, language);

    match language {
        "es" => format!("{} de {month} de {}", day.day(), day.year()),
        "fr" => format!("{} {month} {}", day.day(), day.year()),
        _ => format!("{month} {}, {}", day.day(), day.year()),
    }
}

/// `isoFormat('MMM D')`: `Sep 3`, `sep. 3`, `sept. 3`.
#[must_use]
pub fn short_month_day(day: Date, language: &str) -> String {
    format!("{} {}", short_month_name(day, language), day.day())
}

/// `isoFormat('MMM YY')`: `Feb 26`, `feb. 26`.
#[must_use]
pub fn short_month_and_year(day: Date, language: &str) -> String {
    format!("{} {:02}", short_month_name(day, language), day.year().rem_euclid(100))
}

fn in_language(
    day: Date,
    language: &str,
    en: &'static [&'static str; 12],
    es: &'static [&'static str; 12],
    fr: &'static [&'static str; 12],
) -> &'static str {
    let names = match language {
        "es" => es,
        "fr" => fr,
        _ => en,
    };

    names[usize::try_from(day.month() - 1).unwrap_or_default()]
}

/// `now()` as MySQL stores a `timestamp` column: in whole seconds.
///
/// # Errors
///
/// Fails when the time can't be represented.
pub fn now_seconds() -> laravel::Result<Timestamp> {
    whole_seconds(laravel::now().timestamp())
}

/// `at` as a `timestamp` column keeps it from PHP: its fraction dropped, where MySQL would round it.
///
/// # Errors
///
/// Fails when the time can't be represented.
pub fn whole_seconds(at: Timestamp) -> laravel::Result<Timestamp> {
    Ok(Timestamp::from_second(at.as_second())?)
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
    fn the_history_runs_through_the_current_month() {
        let ends = month_ends(date(2023, 12, 1), date(2024, 12, 10));

        assert_eq!(ends.len(), 13);
        assert_eq!(ends.first(), Some(&date(2023, 12, 31)));
        assert_eq!(ends.last(), Some(&date(2024, 12, 31)));
    }

    #[test]
    fn months_between_counts_calendar_months() {
        assert_eq!(months_between(date(2024, 11, 30), date(2025, 2, 1)), 3);
        assert_eq!(months_between(date(2025, 2, 1), date(2024, 11, 30)), -3);
    }
}
