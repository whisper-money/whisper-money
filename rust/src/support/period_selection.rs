//! `App\Support\PeriodSelection`: the calendar period a page looks at, read from its
//! `?period_type=` and `?period=` query (`month` + `2026-11`, `quarter` + `2026-Q4`, `year` +
//! `2026`). A value that is missing or doesn't match its type is dropped, not rejected: the page
//! then opens on the period in progress.

use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use url::form_urlencoded;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodType {
    Month,
    Quarter,
    Year,
}

impl PeriodType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Year => "year",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "month" => Some(Self::Month),
            "quarter" => Some(Self::Quarter),
            "year" => Some(Self::Year),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodSelection {
    pub period_type: PeriodType,
    /// The first day of the period asked for; `None` for the one in progress.
    pub start: Option<Date>,
}

impl PeriodSelection {
    /// `fromRequest()`, on the query as the `web` group's `TrimStrings` and
    /// `ConvertEmptyStringsToNull` leave it. Like PHP's query parser, the last form of a key wins:
    /// `period=2026-03` keeps its last value, and a `period[]=…` after it makes the key an array,
    /// which is no string, so it is dropped.
    #[must_use]
    pub fn from_request(request: &Request) -> Self {
        let query = request.uri().query().unwrap_or_default();
        let last = |name: &str| {
            let is_array = |key: &str| key.strip_prefix(name).is_some_and(|rest| rest.starts_with('['));
            form_urlencoded::parse(query.as_bytes())
                .filter(|(key, _)| key == name || is_array(key))
                .last()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };

        Self::new(last("period_type").as_deref(), last("period").as_deref())
    }

    #[must_use]
    pub fn new(period_type: Option<&str>, period: Option<&str>) -> Self {
        let period_type = period_type.and_then(PeriodType::parse).unwrap_or(PeriodType::Month);

        Self {
            period_type,
            start: period.and_then(|period| parse_start(period_type, period)),
        }
    }

    /// The first day of the period, or of the one in progress on `today` when none was given.
    #[must_use]
    pub fn start(&self, today: Date) -> Date {
        self.start.unwrap_or_else(|| match self.period_type {
            PeriodType::Month => today.first_of_month(),
            PeriodType::Quarter => quarter_start(today.year(), quarter_of(today)),
            PeriodType::Year => today.first_of_year(),
        })
    }

    /// The `?period=` value naming the period that starts on `start`.
    #[must_use]
    pub fn param(&self, start: Date) -> String {
        let year = php_year(start);
        match self.period_type {
            PeriodType::Month => format!("{year}-{:02}", start.month()),
            PeriodType::Quarter => format!("{year}-Q{}", quarter_of(start)),
            PeriodType::Year => year,
        }
    }

    #[must_use]
    pub fn end(&self, start: Date) -> Date {
        self.shift(start, 1).yesterday().unwrap_or(start)
    }

    #[must_use]
    pub fn previous(&self, start: Date) -> Date {
        self.shift(start, -1)
    }

    /// Whole periods away. A start is always a 1st, so no month overflows. Past 9999-12, where
    /// Carbon carries on and jiff stops, the period ends on its own start: only a hand-typed
    /// `?period=9999` gets there.
    fn shift(&self, start: Date, periods: i32) -> Date {
        let months = match self.period_type {
            PeriodType::Month => periods,
            PeriodType::Quarter => periods * 3,
            PeriodType::Year => periods * 12,
        };

        start.checked_add(months.months()).unwrap_or(start)
    }
}

/// The first day a valid `?period=` names.
fn parse_start(period_type: PeriodType, period: &str) -> Option<Date> {
    let bytes = period.as_bytes();
    let digits = |range: std::ops::Range<usize>| {
        bytes
            .get(range.clone())
            .filter(|part| part.iter().all(u8::is_ascii_digit))
            .and_then(|_| period[range].parse::<i16>().ok())
    };
    let year = digits(0..4)?;

    match (period_type, bytes.len()) {
        (PeriodType::Year, 4) => Date::new(year, 1, 1).ok(),
        (PeriodType::Quarter, 7) if &bytes[4..6] == b"-Q" => match bytes[6] {
            quarter @ b'1'..=b'4' => Some(quarter_start(year, i8::try_from(quarter - b'0').ok()?)),
            _ => None,
        },
        (PeriodType::Month, 7) if bytes[4] == b'-' => {
            let month = i8::try_from(digits(5..7)?)
                .ok()
                .filter(|month| (1..=12).contains(month))?;
            Date::new(year, month, 1).ok()
        }
        _ => None,
    }
}

/// PHP's `Y`: at least four digits, after a `-` for a year before 0.
fn php_year(day: Date) -> String {
    let year = i32::from(day.year());
    let sign = if year < 0 { "-" } else { "" };

    format!("{sign}{:04}", year.abs())
}

fn quarter_of(day: Date) -> i8 {
    (day.month() - 1) / 3 + 1
}

fn quarter_start(year: i16, quarter: i8) -> Date {
    Date::new(year, (quarter - 1) * 3 + 1, 1).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn reads_each_type_and_drops_what_does_not_parse() {
        let cases = [
            (Some("month"), Some("2026-03"), PeriodType::Month, Some("2026-03-01")),
            (
                Some("quarter"),
                Some("2026-Q2"),
                PeriodType::Quarter,
                Some("2026-04-01"),
            ),
            (Some("year"), Some("2025"), PeriodType::Year, Some("2025-01-01")),
            (Some("month"), Some("2026-13"), PeriodType::Month, None),
            (Some("month"), Some("2026-00"), PeriodType::Month, None),
            (Some("month"), Some("2026-3"), PeriodType::Month, None),
            (Some("quarter"), Some("2026-03"), PeriodType::Quarter, None),
            (Some("quarter"), Some("2026-Q5"), PeriodType::Quarter, None),
            (Some("year"), Some("26"), PeriodType::Year, None),
            (Some("week"), Some("2026-03"), PeriodType::Month, Some("2026-03-01")),
            (None, None, PeriodType::Month, None),
            (Some("month"), Some("2026-03\n"), PeriodType::Month, None),
        ];

        for (period_type, period, expected_type, expected_start) in cases {
            let selection = PeriodSelection::new(period_type, period);
            assert_eq!(selection.period_type, expected_type, "{period_type:?} {period:?}");
            assert_eq!(selection.start, expected_start.map(day), "{period_type:?} {period:?}");
        }
    }

    #[test]
    fn year_zero_names_the_year_before_it_as_php_does() {
        let year = PeriodSelection::new(Some("year"), Some("0000"));
        let start = year.start(day("2026-11-27"));

        assert_eq!(year.param(start), "0000");
        assert_eq!(year.param(year.previous(start)), "-0001");
    }

    #[test]
    fn walks_periods_from_their_first_day() {
        let quarter = PeriodSelection::new(Some("quarter"), None);
        let start = quarter.start(day("2026-11-27"));

        assert_eq!(start, day("2026-10-01"));
        assert_eq!(quarter.end(start), day("2026-12-31"));
        assert_eq!(quarter.previous(start), day("2026-07-01"));
        assert_eq!(quarter.param(start), "2026-Q4");

        let year = PeriodSelection::new(Some("year"), None);
        assert_eq!(year.param(year.previous(year.start(day("2026-11-27")))), "2025");
        assert_eq!(year.end(day("2026-01-01")), day("2026-12-31"));
    }
}
