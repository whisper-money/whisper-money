//! What the transactions a filter set matches add up to: `App\Services\TransactionDayTotals` (each
//! day's count and total, for the list's day headers) and `App\Services\TransactionFilterSummary`
//! (count, total, average, the six-month trend and the period before, for the filter summary).
//!
//! Both come from SQL aggregates rather than the rows: the user's share of each row is summed per
//! currency over a day, then converted once at that day's rate, so the headers and the summary agree
//! to the cent. Counts and kind stay one per row, whatever its share.

use std::collections::HashMap;

use laravel::db::{self, AssertSqlSafe, Condition, FromRow, col};
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::models::Transaction;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::transaction_filters::TransactionFilters;
use crate::support::ownership_share::OWNED_AMOUNT_SQL;

/// How many months the trend covers, the filter's last month included.
const TREND_MONTHS: i32 = 6;

/// One day's figures. A day holding an amount with no rate has no total: a figure that skipped it
/// would be wrong.
#[derive(Clone, Copy, Serialize)]
pub struct DayTotal {
    pub count: i64,
    pub total: Option<i64>,
}

#[derive(FromRow)]
struct DayCurrency {
    transaction_date: Date,
    currency_code: String,
    transactions_count: i64,
    amount_sum: i64,
}

#[derive(FromRow)]
struct Signs {
    transactions_count: i64,
    expenses_count: Option<i64>,
    incomes_count: Option<i64>,
}

/// The days in `dates` the `matching` rows fall on, counted over every matching row rather than
/// the page served, so a day the pagination cuts in two shows its whole figure (`forDays`). An
/// empty map is `[]`, as PHP writes it.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn for_days(matching: Condition, dates: &[Date], currency: &str) -> laravel::Result<Value> {
    if dates.is_empty() {
        return Ok(json!([]));
    }

    let days = for_every_day(matching & Transaction::transaction_date.is_in(dates.to_vec()), currency).await?;
    if days.is_empty() {
        return Ok(json!([]));
    }

    Ok(Value::Object(
        days.into_iter()
            .map(|(day, figures)| Ok((day.to_string(), serde_json::to_value(figures)?)))
            .collect::<laravel::Result<_>>()?,
    ))
}

/// Every day the `matching` rows fall on, with its figures (`forEveryDay`), in the order the
/// database first hands each day over, as PHP keeps them.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn for_every_day(matching: Condition, currency: &str) -> laravel::Result<Vec<(Date, DayTotal)>> {
    // The join ignores the account's deletion, so the rows are the ones the list shows.
    let groups = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(matching)
        .select((
            "transactions.transaction_date",
            "transactions.currency_code",
            db::raw!("count(*)").alias("transactions_count"),
            db::raw!(AssertSqlSafe(format!("cast(sum({OWNED_AMOUNT_SQL}) as signed)"))).alias("amount_sum"),
        ))
        .group_by(["transactions.transaction_date", "transactions.currency_code"])
        .get::<DayCurrency>()
        .await?;

    // Only days holding another currency need a rate, so one kept in one currency never reads them.
    let mut rates = ExchangeRates::default();
    let foreign_days: Vec<Date> = groups
        .iter()
        .filter(|group| !group.currency_code.eq_ignore_ascii_case(currency))
        .map(|group| group.transaction_date)
        .collect();
    rates.preload(currency, &foreign_days).await?;

    let mut days: Vec<(Date, DayTotal)> = Vec::new();
    let mut positions: HashMap<Date, usize> = HashMap::new();
    for group in groups {
        let converted = rates
            .convert_or_null(&group.currency_code, currency, group.amount_sum, group.transaction_date)
            .await?;
        let position = *positions.entry(group.transaction_date).or_insert_with(|| {
            days.push((
                group.transaction_date,
                DayTotal {
                    count: 0,
                    total: Some(0),
                },
            ));
            days.len() - 1
        });
        let day = &mut days[position].1;
        day.count += group.transactions_count;
        day.total = day.total.zip(converted).map(|(total, converted)| total + converted);
    }

    Ok(days)
}

/// What every row `filters` match adds up to, in `currency` (`TransactionFilterSummary::summarize`).
///
/// # Errors
///
/// Fails when the rows, the categories or budgets a filter widens to, or the rates can't be read.
pub async fn summarize(filters: &TransactionFilters, currency: &str) -> laravel::Result<Value> {
    let figures = figures(filters, currency).await?;

    Ok(json!({
        "count": figures.count,
        "total": figures.total,
        "average": figures.average,
        "kind": kind(figures.expenses, figures.incomes),
        "currency": currency,
        "trend": trend(filters, currency).await?,
        "previous": previous(filters, currency).await?,
    }))
}

struct Figures {
    count: i64,
    expenses: i64,
    incomes: i64,
    total: Option<i64>,
    average: Option<i64>,
}

/// How many rows match, of each sign, and their total and average.
async fn figures(filters: &TransactionFilters, currency: &str) -> laravel::Result<Figures> {
    let matching = filters.matching().await?;
    let signs = db::table("transactions")
        .filter(matching.clone())
        .select((
            db::raw!("count(*)").alias("transactions_count"),
            db::raw!("sum(case when transactions.amount < 0 then 1 else 0 end)").alias("expenses_count"),
            db::raw!("sum(case when transactions.amount > 0 then 1 else 0 end)").alias("incomes_count"),
        ))
        .first::<Signs>()
        .await?;
    let count = signs.as_ref().map_or(0, |signs| signs.transactions_count);
    let total = if count == 0 {
        Some(0)
    } else {
        sum_of_days(for_every_day(matching, currency).await?.iter().map(|(_, day)| day))
    };

    Ok(Figures {
        count,
        expenses: signs.as_ref().and_then(|signs| signs.expenses_count).unwrap_or(0),
        incomes: signs.as_ref().and_then(|signs| signs.incomes_count).unwrap_or(0),
        total,
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "minor units fit"
        )]
        average: total.map(|total| {
            if count == 0 {
                total
            } else {
                (total as f64 / count as f64).round() as i64
            }
        }),
    })
}

/// Month by month over the six months ending in the filter's last month (or this one), the
/// filter's own range set aside for that window's.
async fn trend(filters: &TransactionFilters, currency: &str) -> laravel::Result<Vec<Value>> {
    let last = filters
        .date_to
        .as_deref()
        .and_then(crate::rules::parse_day)
        .unwrap_or_else(|| laravel::now().date());
    let end = last.last_of_month();
    let start = end.first_of_month().saturating_sub((TREND_MONTHS - 1).months());

    let window = TransactionFilters {
        date_from: Some(start.to_string()),
        date_to: Some(end.to_string()),
        ..filters.clone()
    };
    let days = for_every_day(window.matching().await?, currency).await?;

    Ok((0..TREND_MONTHS)
        .map(|offset| {
            let month = start.saturating_add(offset.months());
            let in_month = days
                .iter()
                .filter(|(day, _)| day.year() == month.year() && day.month() == month.month())
                .map(|(_, figures)| figures);
            json!({ "month": month.strftime("%Y-%m").to_string(), "total": sum_of_days(in_month) })
        })
        .collect())
}

/// The same figures over the period of the same length ending the day before the filter's starts:
/// as many months back for a range of whole calendar months, as many days back otherwise. Only a
/// range with both ends has a length to compare.
async fn previous(filters: &TransactionFilters, currency: &str) -> laravel::Result<Value> {
    let (Some(from), Some(to)) = (
        filters.date_from.as_deref().and_then(crate::rules::parse_day),
        filters.date_to.as_deref().and_then(crate::rules::parse_day),
    ) else {
        return Ok(Value::Null);
    };
    if to < from {
        return Ok(Value::Null);
    }

    let whole_months = (from.day() == 1 && to == to.last_of_month())
        .then(|| i32::from(to.year() - from.year()) * 12 + i32::from(to.month() - from.month()) + 1);
    let previous_to = from.yesterday()?;
    let previous_from = match whole_months {
        Some(months) => from.saturating_sub(months.months()),
        None => previous_to.saturating_sub((to - from).get_days().days()),
    };

    let figures = figures(
        &TransactionFilters {
            date_from: Some(previous_from.to_string()),
            date_to: Some(previous_to.to_string()),
            ..filters.clone()
        },
        currency,
    )
    .await?;

    Ok(json!({
        "date_from": previous_from.to_string(),
        "date_to": previous_to.to_string(),
        "months": whole_months,
        "days": (previous_to - previous_from).get_days() + 1,
        "count": figures.count,
        "total": figures.total,
        "average": figures.average,
    }))
}

fn sum_of_days<'a>(days: impl IntoIterator<Item = &'a DayTotal>) -> Option<i64> {
    days.into_iter()
        .try_fold(0, |sum, day| day.total.map(|total| sum + total))
}

fn kind(expenses: i64, incomes: i64) -> &'static str {
    match (expenses > 0, incomes > 0) {
        (true, false) => "expense",
        (false, true) => "income",
        _ => "mixed",
    }
}
