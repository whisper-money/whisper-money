//! `App\Http\Controllers\CashflowController`: the cashflow page, and
//! `App\Http\Controllers\Api\CashflowAnalyticsController` under `/api/cashflow`, the figures it draws.

pub mod analytics;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::features;
use crate::models::User;
use crate::rules::{laravel_uuid, php_boolean, strict_day};
use crate::services::forecast::rest_of_month;

/// A custom range longer than this is dropped: a typo like 0026 would scan two millennia.
const MAX_CUSTOM_RANGE_YEARS: i16 = 10;

#[laravel::query]
pub struct PageQuery {
    period_type: Option<String>,
    period: Option<String>,
    from: Option<String>,
    to: Option<String>,
    compare: Option<String>,
    category: Option<String>,
}

/// The period on screen, the comparison and the category it isolates, read from the query and
/// dropped rather than rejected when they don't make sense. The categories, accounts and banks are
/// shared props. Behind the Forecast flag, deferred, what the forecast still expects for the rest
/// of the month in progress.
// @parity route:GET /cashflow
// @parity inertia:cashflow/index
pub async fn show(Authenticated(user): Authenticated<User>, Query(query): Query<PageQuery>) -> laravel::Result<Page> {
    let forecast = user.features().active(features::forecast).await?;
    let compare = non_blank(query.compare.as_deref()).is_some_and(php_boolean);
    let category = non_blank(query.category.as_deref())
        .filter(|category| compare && laravel_uuid(category).is_some())
        .map(str::to_owned);

    let custom = (non_blank(query.period_type.as_deref()) == Some("custom"))
        .then(|| custom_range(non_blank(query.from.as_deref()), non_blank(query.to.as_deref())))
        .flatten();
    let (period, period_type, from, to) = match custom {
        Some((from, to)) => (None, "custom".to_owned(), Some(from.to_string()), Some(to.to_string())),
        None => {
            let period_type = non_blank(query.period_type.as_deref())
                .filter(|kind| ["month", "quarter", "year"].contains(kind))
                .unwrap_or("month");
            let period = non_blank(query.period.as_deref()).filter(|period| valid_period(period, period_type));
            (period.map(str::to_owned), period_type.to_owned(), None, None)
        }
    };

    Ok(inertia::render(
        "cashflow/index",
        props! {
            period => period,
            periodType => period_type,
            from => from,
            to => to,
            compare => compare,
            category => category,
            if forecast {
                forecastRestOfMonth => inertia::defer(async move || {
                    let mut user = user;
                    let space_id = user.active_space().await?.id;
                    rest_of_month::for_user(&user, space_id).await
                }),
            }
        },
    ))
}

/// A query value as the controller reads it, after `TrimStrings` and `ConvertEmptyStringsToNull`.
fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// `PeriodSelection::validPeriod`: `2026-11`, `2026-Q4` or `2026` for its type.
fn valid_period(period: &str, period_type: &str) -> bool {
    let bytes = period.as_bytes();
    let year = |bytes: &[u8]| bytes.len() >= 4 && bytes[..4].iter().all(u8::is_ascii_digit);
    match period_type {
        "quarter" => bytes.len() == 7 && year(bytes) && &bytes[4..6] == b"-Q" && (b'1'..=b'4').contains(&bytes[6]),
        "year" => bytes.len() == 4 && year(bytes),
        _ => {
            bytes.len() == 7
                && year(bytes)
                && bytes[4] == b'-'
                && matches!(&bytes[5..], [b'0', b'1'..=b'9'] | [b'1', b'0'..=b'2'])
        }
    }
}

/// `CustomDateRange::fromRequest`: two real `Y-m-d` days, in order, at most ten years apart.
fn custom_range(from: Option<&str>, to: Option<&str>) -> Option<(Date, Date)> {
    let (from, to) = (strict_day(from?)?, strict_day(to?)?);
    if from > to || add_years_overflowing(from, MAX_CUSTOM_RANGE_YEARS) < to {
        return None;
    }

    Some((from, to))
}

/// Carbon's `addYears`, which overflows: 29 February plus a year is 1 March.
fn add_years_overflowing(day: Date, years: i16) -> Date {
    let landed = day.saturating_add(i64::from(years).years());
    if landed.day() == day.day() {
        landed
    } else {
        landed.saturating_add(1.day())
    }
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    #[test]
    fn a_period_matches_its_type() {
        assert!(valid_period("2025-03", "month"));
        assert!(!valid_period("2025-3", "month"));
        assert!(!valid_period("2025-13", "month"));
        assert!(valid_period("2025-Q3", "quarter"));
        assert!(!valid_period("2025-Q5", "quarter"));
        assert!(!valid_period("2025-03", "quarter"));
        assert!(valid_period("2025", "year"));
    }

    #[test]
    fn a_custom_range_is_real_ordered_and_at_most_ten_years_long() {
        assert!(custom_range(Some("2026-09-01"), Some("2026-11-30")).is_some());
        assert!(custom_range(Some("2026-11-30"), Some("2026-09-01")).is_none());
        assert!(custom_range(Some("2026-02-31"), Some("2026-03-31")).is_none());
        assert!(custom_range(Some("2000-01-01"), Some("2026-01-01")).is_none());
        assert!(custom_range(Some("2016-02-29"), Some("2026-03-01")).is_some());
        assert_eq!(add_years_overflowing(date(2016, 2, 29), 10), date(2026, 3, 1));
    }
}
