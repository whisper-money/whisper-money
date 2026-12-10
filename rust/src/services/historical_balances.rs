//! `LoanBalanceGeneratorService` and `RealEstateBalanceGeneratorService`, which are the same
//! interpolation: what a loan was taken out for or a property bought for, on the day it happened,
//! drawn as a straight line to what it is worth today.

use laravel::model::row;
use laravel::time::civil::Date;

use crate::models::{Account, AccountBalance};
use crate::support::dates::add_months_overflowing;

/// Rows upserted per statement: an old start date gives a long monthly series.
const UPSERT_CHUNK_SIZE: usize = 500;

/// The straight line a balance history is drawn along, from `start_amount` on `start_date` to
/// `current_amount` on the owner's today.
#[derive(Clone, Copy, Debug)]
pub struct BalanceLine {
    pub start_date: Date,
    pub start_amount: i64,
    pub current_amount: i64,
}

/// Writes the line's balances on its start date, on the 1st of every month after it, and on
/// today, keeping only those from `from` through `to` (the whole line when left out); each is
/// interpolated against the whole line all the same. A balance already on one of those days is
/// overwritten: `generateHistoricalBalances()`.
///
/// # Errors
///
/// Fails when the owner or the balances can't be read or written.
pub async fn generate(
    account: &Account,
    line: BalanceLine,
    from: Option<Date>,
    to: Option<Date>,
) -> laravel::Result<()> {
    let today = account.owner_today().await?;
    if line.start_date > today {
        return Ok(());
    }

    let total_days = (today - line.start_date).get_days();
    if total_days == 0 {
        return upsert(account, &[(today, line.current_amount)]).await;
    }

    let dates = dates_between(
        line.start_date,
        today,
        from.unwrap_or(line.start_date),
        to.unwrap_or(today),
    );
    let balances: Vec<(Date, i64)> = dates
        .into_iter()
        .map(|date| (date, interpolate(line, (date - line.start_date).get_days(), total_days)))
        .collect();

    for chunk in balances.chunks(UPSERT_CHUNK_SIZE) {
        upsert(account, chunk).await?;
    }

    Ok(())
}

/// The start date, the 1st of each month after it until today, and today, within `range_start`
/// through `range_end`. The month after the start is reached with Carbon's overflowing
/// `addMonth`, so a start on 30 January skips February.
fn dates_between(start: Date, today: Date, range_start: Date, range_end: Date) -> Vec<Date> {
    let in_range = |date: Date| date >= range_start && date <= range_end;
    let mut dates = Vec::new();

    if in_range(start) {
        dates.push(start);
    }

    let mut first_of_month = add_months_overflowing(start, 1).first_of_month();
    while first_of_month <= today {
        if in_range(first_of_month) && first_of_month != today {
            dates.push(first_of_month);
        }
        first_of_month = add_months_overflowing(first_of_month, 1);
    }

    if start != today && in_range(today) {
        dates.push(today);
    }

    dates
}

/// PHP's `(int) round($start + ($current - $start) * ($elapsed / $total))`, in the same float
/// operations so it rounds the same.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "PHP computes the balance in floats too"
)]
fn interpolate(line: BalanceLine, elapsed_days: i32, total_days: i32) -> i64 {
    let ratio = f64::from(elapsed_days) / f64::from(total_days);

    (line.start_amount as f64 + (line.current_amount - line.start_amount) as f64 * ratio).round() as i64
}

async fn upsert(account: &Account, balances: &[(Date, i64)]) -> laravel::Result<()> {
    let rows = balances.iter().map(|(date, balance)| {
        row!(AccountBalance {
            account_id: account.id,
            balance_date: *date,
            balance: *balance,
        })
    });

    AccountBalance::upsert(
        rows,
        (AccountBalance::account_id, AccountBalance::balance_date),
        (AccountBalance::balance,),
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    #[test]
    fn the_dates_run_from_the_start_through_the_firsts_of_the_month_to_today() {
        let dates = dates_between(
            date(2025, 11, 20),
            date(2026, 2, 10),
            date(2025, 11, 20),
            date(2026, 2, 10),
        );

        assert_eq!(
            dates,
            [
                date(2025, 11, 20),
                date(2025, 12, 1),
                date(2026, 1, 1),
                date(2026, 2, 1),
                date(2026, 2, 10)
            ]
        );
    }

    #[test]
    fn a_start_late_in_january_skips_february() {
        let dates = dates_between(date(2025, 1, 30), date(2025, 4, 5), date(2025, 1, 1), date(2025, 4, 5));

        assert_eq!(
            dates,
            [date(2025, 1, 30), date(2025, 3, 1), date(2025, 4, 1), date(2025, 4, 5)]
        );
    }

    #[test]
    fn today_on_the_first_of_the_month_is_written_once() {
        let dates = dates_between(
            date(2025, 12, 15),
            date(2026, 1, 1),
            date(2025, 12, 15),
            date(2026, 1, 1),
        );

        assert_eq!(dates, [date(2025, 12, 15), date(2026, 1, 1)]);
    }

    #[test]
    fn the_balance_is_interpolated_and_rounded_half_away_from_zero() {
        let line = BalanceLine {
            start_date: date(2025, 1, 1),
            start_amount: 100,
            current_amount: 0,
        };

        assert_eq!(interpolate(line, 1, 2), 50);
        assert_eq!(interpolate(line, 1, 8), 88);
        assert_eq!(interpolate(line, 3, 3), 0);
    }
}
