//! `App\Services\AccountMetricsService::getAccountMetrics`: what the accounts page draws on each
//! account, its balance against last month's and a twelve-month sparkline.
//!
//! The net worth evolutions (`getNetWorthEvolution`, `getNetWorthDailyEvolution`) come with the
//! net worth pages (C3).

use laravel::str::Uuid;
use laravel::time::civil::{Date, date};
use laravel::time::{Timestamp, tz};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::models::Account;
use crate::services::balance_lookup::BalanceLookup;
use crate::services::exchange_rates::ExchangeRates;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountMetrics {
    current_balance: i64,
    previous_balance: i64,
    diff: i64,
    invested_amount: Option<i64>,
    history: Vec<Value>,
}

/// Each account's balance at the end of the last thirteen months up to the owner's `today`, in
/// the user's currency, keyed by account id: the current and previous month's, their difference,
/// the invested amount of an account that keeps one, and the history with `Jan` (this year's
/// months) or `Jan '25` labels. An archived account reads 0 from the moment it was archived.
///
/// Like PHP, it serializes as an empty list when there are no accounts.
///
/// # Errors
///
/// Fails when the balances or the exchange rates can't be read.
pub async fn for_accounts(user_currency: &str, accounts: &[Account], today: Date) -> laravel::Result<Value> {
    let range_start = months_before(today, 12).first_of_month();
    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let lookup = BalanceLookup::for_accounts(&ids, range_start, today).await?;
    let month_ends = month_ends(range_start, today);

    let mut rates = ExchangeRates::default();
    if accounts
        .iter()
        .any(|account| !account.currency_code.eq_ignore_ascii_case(user_currency))
    {
        rates.preload(user_currency, &month_ends).await?;
    }

    let mut metrics = Map::new();
    for account in accounts {
        let mut history = Vec::with_capacity(month_ends.len());
        for month_end in &month_ends {
            let balance = balance_at(&lookup, account, *month_end);
            let mut point = json!({
                "date": month_label(*month_end, today.year()),
                "value": rates.convert(&account.currency_code, user_currency, balance, *month_end).await?,
            });
            if account.r#type.supports_invested_amount() {
                point["investedAmount"] = json!(invested_amount_at(&lookup, account, *month_end));
            }
            history.push(point);
        }

        let value = |point: Option<&Value>| point.and_then(|point| point["value"].as_i64()).unwrap_or(0);
        let current_balance = value(history.last());
        let previous_balance = value(history.len().checked_sub(2).and_then(|index| history.get(index)));
        let invested_amount = account
            .r#type
            .supports_invested_amount()
            .then(|| invested_amount_at(&lookup, account, today))
            .flatten();

        metrics.insert(
            account.id.to_string(),
            serde_json::to_value(AccountMetrics {
                current_balance,
                previous_balance,
                diff: current_balance - previous_balance,
                invested_amount,
                history,
            })?,
        );
    }

    Ok(if metrics.is_empty() {
        json!([])
    } else {
        Value::Object(metrics)
    })
}

fn balance_at(lookup: &BalanceLookup, account: &Account, day: Date) -> i64 {
    if account.is_archived_on(end_of_day(day)) {
        return 0;
    }

    lookup.balance_at(account.id, day)
}

/// Dropped once the account is archived, so it can't contradict a zeroed balance.
fn invested_amount_at(lookup: &BalanceLookup, account: &Account, day: Date) -> Option<i64> {
    if account.is_archived_on(end_of_day(day)) {
        return None;
    }

    lookup.invested_amount_at(account.id, day)
}

/// The last instant of the day in the app's timezone (UTC), as PHP reads `localToday()`.
fn end_of_day(day: Date) -> Timestamp {
    day.at(23, 59, 59, 999_999_999)
        .to_zoned_datetime(tz::TimeZone::UTC)
        .expect("a UTC time exists")
        .timestamp()
}

/// Carbon's `subMonths`, which overflows into the next month: 29 February less twelve months is
/// 1 March.
fn months_before(day: Date, months: i16) -> Date {
    let total = i32::from(day.year()) * 12 + i32::from(day.month()) - 1 - i32::from(months);
    let (year, month) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    #[allow(clippy::cast_possible_truncation, reason = "a calendar year and month")]
    let first = date(year as i16, month as i8, 1);
    let overflow = i32::from(day.day()) - i32::from(first.days_in_month());

    if overflow > 0 {
        first
            .last_of_month()
            .saturating_add(laravel::time::ToSpan::days(i64::from(overflow)))
    } else {
        date(first.year(), first.month(), day.day())
    }
}

/// The last day of every month from `start`'s through `end`'s.
fn month_ends(start: Date, end: Date) -> Vec<Date> {
    let last = end.first_of_month();
    std::iter::successors(Some(start.first_of_month()), |month| {
        Some(months_before(*month, -1)).filter(|next| *next <= last)
    })
    .map(Date::last_of_month)
    .collect()
}

fn month_label(day: Date, current_year: i16) -> String {
    let month = MONTHS[usize::try_from(day.month() - 1).unwrap_or_default()];
    if day.year() == current_year {
        return month.to_owned();
    }

    format!("{month} '{:02}", day.year().rem_euclid(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twelve_months_before_a_leap_day_overflows_into_march() {
        assert_eq!(months_before(date(2024, 2, 29), 12), date(2023, 3, 1));
        assert_eq!(months_before(date(2024, 1, 31), 12), date(2023, 1, 31));
        assert_eq!(months_before(date(2024, 3, 15), -1), date(2024, 4, 15));
    }

    #[test]
    fn the_history_runs_through_the_current_month() {
        let ends = month_ends(date(2023, 12, 1), date(2024, 12, 10));

        assert_eq!(ends.len(), 13);
        assert_eq!(ends.first(), Some(&date(2023, 12, 31)));
        assert_eq!(ends.last(), Some(&date(2024, 12, 31)));
    }

    #[test]
    fn months_of_other_years_carry_the_year() {
        assert_eq!(month_label(date(2024, 5, 31), 2024), "May");
        assert_eq!(month_label(date(2023, 12, 31), 2024), "Dec '23");
    }
}
