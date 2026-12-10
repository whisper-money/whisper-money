//! Validation rules shared by several forms, ported from `app/Rules`.

use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime};
use laravel::validation::{Field, Message, RuleError, ValidationRule};

const MIN_YEAR: i16 = 1900;
const MAX_YEAR: i16 = 9999;

/// Laravel's `date` rule and `App\Rules\StorableDate` together: a calendar day, written as
/// `Y-m-d` or as a date-time starting with one, in a year a MySQL `DATE` column stores and a person
/// can mean (1900 to 9999).
///
/// Partial: PHP's `date` takes anything `strtotime` reads (`tomorrow`, `10 September 2026`…),
/// which is refused here.
pub struct StorableDate;

impl ValidationRule for StorableDate {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value.and_then(|value| value.as_str()) else {
            return Err(field.reject("The :attribute field must be a valid date."));
        };
        let Some(date) = parse_day(value) else {
            return Err(field.reject("The :attribute field must be a valid date."));
        };

        if !(MIN_YEAR..=MAX_YEAR).contains(&date.year()) {
            return Err(field.reject(
                Message::new("The :attribute must be a date between :min and :max.")
                    .with("min", MIN_YEAR.to_string())
                    .with("max", MAX_YEAR.to_string()),
            ));
        }

        Ok(())
    }
}

/// `after_or_equal:1900-01-01`, the floor on a purchase or loan start date: an ancient year would
/// draw a balance history centuries long.
pub struct NotBefore1900;

impl ValidationRule for NotBefore1900 {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let day = field.value.and_then(|value| value.as_str()).and_then(parse_day);
        if day.is_some_and(|day| day.year() < MIN_YEAR) {
            return Err(field.reject("The :attribute field must be a date after or equal to 1900-01-01."));
        }

        Ok(())
    }
}

/// The day a date or date-time is on, as written: `2026-01-05` and `2026-01-05T10:00:00` are both
/// the 5th of January, whatever the time's offset. A time that isn't one refuses the whole value.
pub fn parse_day(value: &str) -> Option<Date> {
    let value = value.trim();
    let (day, rest) = value.split_at_checked(10).unwrap_or((value, ""));
    let valid_time = rest.is_empty() || value.parse::<DateTime>().is_ok() || value.parse::<Timestamp>().is_ok();
    if !valid_time {
        return None;
    }

    day.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_read_from_a_date_or_a_date_time() {
        assert_eq!(parse_day("2026-01-05").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05T10:00:00").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05 10:00:00").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-02-30"), None);
        assert_eq!(parse_day("not-a-date"), None);
        assert_eq!(parse_day("2026-01-05T10:00:00+01:00").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05T10:00:00Z").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05x"), None);
        assert_eq!(parse_day("2026-01-05T99:99"), None);
    }
}
