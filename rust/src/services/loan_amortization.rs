//! `App\Services\LoanAmortizationService`: a loan's fixed monthly payment, what is left to pay
//! after some of them, and the months ahead projected from the last balance the user recorded.
//!
//! Amounts are in the loan currency's minor units: the formulas are homogeneous in the principal,
//! so they need no currency. They run in floats as PHP's do, so they round the same.
//!
//! The settings and detail routes only write loans; `projection`, `balance_at` and
//! `remaining_months` are for the account page (B2c) and the balance evolution API.

use std::collections::BTreeMap;

use laravel::time::civil::Date;

use crate::models::{AccountBalance, LoanDetail};
use crate::support::dates::months_between;

/// A loan's terms as the formulas read them.
#[derive(Clone, Copy, Debug)]
pub struct LoanTerms {
    pub principal: i64,
    /// Percent a year, such as 3.5.
    pub annual_rate: f64,
    pub term_months: i64,
}

impl LoanTerms {
    /// # Panics
    ///
    /// Not for a stored detail: its `decimal(5,3)` rate always prints as a number.
    #[must_use]
    pub fn of(detail: &LoanDetail) -> Self {
        Self {
            principal: detail.original_amount,
            annual_rate: annual_rate(detail),
            term_months: i64::from(detail.loan_term_months),
        }
    }

    /// `M = P * r(1+r)^n / ((1+r)^n - 1)`: `calculateMonthlyPayment()`.
    #[must_use]
    pub fn monthly_payment(self) -> i64 {
        if self.term_months <= 0 {
            return 0;
        }

        let rate = monthly_rate(self.annual_rate);
        if rate == 0.0 {
            return round(self.principal as f64 / self.term_months as f64);
        }

        let factor = (1.0 + rate).powf(self.term_months as f64);

        round(self.principal as f64 * (rate * factor) / (factor - 1.0))
    }

    /// `B(k) = P * ((1+r)^n - (1+r)^k) / ((1+r)^n - 1)`, what is left after `payments_made`
    /// payments: `calculateRemainingBalance()`.
    #[must_use]
    pub fn remaining_balance(self, payments_made: i64) -> i64 {
        if payments_made >= self.term_months {
            return 0;
        }
        if payments_made <= 0 {
            return self.principal;
        }

        let rate = monthly_rate(self.annual_rate);
        if rate == 0.0 {
            let paid = self.principal as f64 / self.term_months as f64 * payments_made as f64;
            return round(self.principal as f64 - paid).max(0);
        }

        let factor_n = (1.0 + rate).powf(self.term_months as f64);
        let factor_k = (1.0 + rate).powf(payments_made as f64);

        round(self.principal as f64 * (factor_n - factor_k) / (factor_n - 1.0)).max(0)
    }
}

/// The balance at the end of each of the next `months_ahead` months, keyed `Y-m`: projected from
/// the last balance recorded, or from the loan's own schedule when there is none (`today`, the
/// owner's, anchors it then): `generateProjection()`.
///
/// # Errors
///
/// Fails when the balances can't be read.
pub async fn projection(detail: &LoanDetail, today: Date, months_ahead: i64) -> laravel::Result<BTreeMap<String, i64>> {
    let last_balance = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(detail.account_id))
        .order_by(AccountBalance::balance_date.desc())
        .first()
        .await?;

    let Some(last_balance) = last_balance else {
        return Ok(projection_from_original(detail, today, months_ahead));
    };

    Ok(projection_from_balance(
        last_balance.balance,
        last_balance.balance_date,
        annual_rate(detail),
        remaining_months(detail, last_balance.balance_date),
        months_ahead,
    ))
}

/// The next `months_ahead` month-ends from a balance known on `from`, amortized over what is left
/// of the term: `projectFromBalance()`.
#[must_use]
pub fn projection_from_balance(
    balance: i64,
    from: Date,
    annual_rate: f64,
    remaining_months: i64,
    months_ahead: i64,
) -> BTreeMap<String, i64> {
    let terms = LoanTerms {
        principal: balance,
        annual_rate,
        term_months: remaining_months,
    };

    (1..=months_ahead.min(remaining_months))
        .map(|month| (month_key(add_months(from, month)), terms.remaining_balance(month)))
        .collect()
}

/// How many payments are left from `from`'s month on: `calculateRemainingMonths()`.
#[must_use]
pub fn remaining_months(detail: &LoanDetail, from: Date) -> i64 {
    let elapsed = i64::from(months_between(detail.start_date, from));

    (i64::from(detail.loan_term_months) - elapsed).max(0)
}

/// What the loan owes on `date`: the last balance recorded by then, amortized over the months
/// since, or the loan's own schedule when none was: `getBalanceAtDate()`.
///
/// # Errors
///
/// Fails when the balances can't be read.
pub async fn balance_at(detail: &LoanDetail, date: Date) -> laravel::Result<i64> {
    let latest = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(detail.account_id) & AccountBalance::balance_date.le(date))
        .order_by(AccountBalance::balance_date.desc())
        .first()
        .await?;

    let Some(latest) = latest else {
        let terms = LoanTerms::of(detail);
        let elapsed = i64::from(months_between(detail.start_date, date));
        return Ok(match elapsed {
            _ if elapsed >= terms.term_months => 0,
            _ if elapsed <= 0 => terms.principal,
            _ => terms.remaining_balance(elapsed),
        });
    };

    let months_since = i64::from(months_between(latest.balance_date, date));
    if months_since <= 0 {
        return Ok(latest.balance);
    }

    let remaining = remaining_months(detail, latest.balance_date);
    if remaining <= 0 {
        return Ok(0);
    }

    Ok(LoanTerms {
        principal: latest.balance,
        annual_rate: annual_rate(detail),
        term_months: remaining,
    }
    .remaining_balance(months_since))
}

/// The loan's own schedule from the owner's today, for a loan with no balance recorded:
/// `projectFromOriginal()`. Carbon's fractional `diffInMonths` truncates to the whole months
/// between the start's month and today's.
fn projection_from_original(detail: &LoanDetail, today: Date, months_ahead: i64) -> BTreeMap<String, i64> {
    let terms = LoanTerms::of(detail);
    let paid = i64::from(months_between(detail.start_date, today)).max(0);

    (1..=months_ahead.min(terms.term_months - paid))
        .map(|month| {
            (
                month_key(add_months(today, month)),
                terms.remaining_balance(paid + month),
            )
        })
        .collect()
}

/// The stored rate as PHP reads the `decimal:3` string: `(float) "3.500"`.
fn annual_rate(detail: &LoanDetail) -> f64 {
    detail
        .annual_interest_rate
        .to_string()
        .parse()
        .expect("a decimal reads as a float")
}

fn monthly_rate(annual_rate: f64) -> f64 {
    (annual_rate / 100.0) / 12.0
}

/// Carbon's `addMonthsNoOverflow`, which clamps as jiff does.
fn add_months(date: Date, months: i64) -> Date {
    date.saturating_add(laravel::time::ToSpan::months(months))
}

fn month_key(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "PHP's (int) round() of a minor-unit amount"
)]
fn round(value: f64) -> i64 {
    value.round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loan(principal: i64, annual_rate: f64, term_months: i64) -> LoanTerms {
        LoanTerms {
            principal,
            annual_rate,
            term_months,
        }
    }

    #[test]
    fn a_thirty_year_mortgage_pays_about_898_a_month() {
        assert_eq!(loan(20_000_000, 3.5, 360).monthly_payment(), 89_809);
    }

    #[test]
    fn a_zero_rate_loan_is_split_evenly() {
        assert_eq!(loan(12_000_000, 0.0, 120).monthly_payment(), 100_000);
    }

    #[test]
    fn a_loan_without_a_term_has_no_payment() {
        assert_eq!(loan(20_000_000, 3.5, 0).monthly_payment(), 0);
    }

    #[test]
    fn a_year_of_payments_leaves_most_of_the_principal() {
        let remaining = loan(20_000_000, 3.5, 360).remaining_balance(12);

        assert!((19_500_000..19_800_000).contains(&remaining));
    }

    #[test]
    fn nothing_is_left_once_every_payment_is_made() {
        assert_eq!(loan(20_000_000, 3.5, 360).remaining_balance(360), 0);
        assert_eq!(loan(20_000_000, 3.5, 360).remaining_balance(400), 0);
    }

    #[test]
    fn the_whole_principal_is_left_before_any_payment() {
        assert_eq!(loan(20_000_000, 3.5, 360).remaining_balance(0), 20_000_000);
    }

    #[test]
    fn a_zero_rate_loan_goes_down_evenly() {
        assert_eq!(loan(12_000_000, 0.0, 120).remaining_balance(60), 6_000_000);
    }

    #[test]
    fn the_projection_goes_down_month_after_month() {
        let today = laravel::time::civil::date(2026, 3, 1);
        let projection: Vec<i64> = projection_from_balance(20_000_000, today, 3.5, 360, 6)
            .into_values()
            .collect();

        assert_eq!(projection.len(), 6);
        assert!(projection.windows(2).all(|pair| pair[1] < pair[0]));
    }

    #[test]
    fn the_projection_stops_with_the_loan() {
        let today = laravel::time::civil::date(2026, 3, 1);

        assert_eq!(projection_from_balance(100_000, today, 3.5, 3, 12).len(), 3);
    }
}
