//! One account's balance over a range, for its chart: what `DashboardAnalyticsController`'s
//! `accountBalanceEvolution` and `accountDailyBalanceEvolution` answer. Monthly, a loan or a
//! property also gets the next twelve months projected.
//!
//! Points are JSON maps rather than a struct: PHP orders their keys differently for a recorded
//! month and a projected one, and the chart reads them in that order.

use laravel::time::civil::{Date, date};
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Map, Value, json};

use crate::enums::AccountType;
use crate::models::{Account, LoanDetail, RealEstateDetail, User};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::loan_amortization;
use crate::services::period::Period;
use crate::support::dates::{days_between, end_of_day, unix_seconds, utc, year_month};
use crate::support::money::round_half_away;

const MONTHS_PROJECTED: i64 = 12;

type Point = Map<String, Value>;

/// The account's balance at the end of each month of the period, then, for a loan or a property, the next twelve months projected from the owner's today.
///
/// # Errors
///
/// Fails when the details, balances or exchange rates can't be read.
pub async fn monthly(user: &User, account: Account, period: Period) -> laravel::Result<Value> {
    let chart = Chart::load(user, account).await?;
    let mut rates = ExchangeRates::default();
    let lookup = chart
        .lookup(period.from.date().first_of_month(), period.to.date())
        .await?;

    let mut points = Vec::new();
    let mut last_value = None;
    for month_end in period.month_ends() {
        let mut point = Point::new();
        point.insert("month".into(), json!(year_month(month_end)));
        let (value, entries) = chart
            .point_at(&lookup, month_end, period.day_end(month_end), &mut rates)
            .await?;
        point.extend(entries);
        points.push(point);
        last_value = Some(value);
    }

    let today = user.local_today();
    let app_today = laravel::now().date();
    let projected = match chart.account.r#type {
        AccountType::Loan => chart.loan_projection(today, app_today, &mut rates).await?,
        AccountType::RealEstate => {
            chart
                .real_estate_projection(last_value.unwrap_or(0), today, &mut rates)
                .await?
        }
        _ => Vec::new(),
    };
    points.extend(projected);

    Ok(chart.response(points))
}

/// The account's balance at the end of every day of the period.
///
/// # Errors
///
/// Fails when the details, balances or exchange rates can't be read.
pub async fn daily(user: &User, account: Account, period: Period) -> laravel::Result<Value> {
    let chart = Chart::load(user, account).await?;
    let mut rates = ExchangeRates::default();
    let lookup = chart.lookup(period.from.date(), period.to.date()).await?;

    let mut points = Vec::new();
    for day in days_between(period.from.date(), period.last_whole_day()) {
        let mut point = Point::new();
        point.insert("date".into(), json!(day.to_string()));
        let (_, entries) = chart.point_at(&lookup, day, period.day_end(day), &mut rates).await?;
        point.extend(entries);
        points.push(point);
    }

    Ok(chart.response(points))
}

/// What every point is read with: the account and its details, a property's linked mortgage, and
/// the user's currency when it isn't the account's.
struct Chart {
    account: Account,
    real_estate: Option<RealEstateDetail>,
    mortgage: Option<(Account, Option<LoanDetail>)>,
    display_currency: Option<String>,
}

impl Chart {
    async fn load(user: &User, account: Account) -> laravel::Result<Self> {
        let real_estate = if account.r#type == AccountType::RealEstate {
            account.real_estate_detail().first().await?
        } else {
            None
        };
        let mortgage = match &real_estate {
            Some(detail) => match detail.linked_loan_account().first().await? {
                Some(loan) => {
                    let terms = loan.loan_detail().first().await?;
                    Some((loan, terms))
                }
                None => None,
            },
            None => None,
        };
        let display_currency =
            (!account.currency_code.eq_ignore_ascii_case(&user.currency_code)).then(|| user.currency_code.clone());

        Ok(Self {
            account,
            real_estate,
            mortgage,
            display_currency,
        })
    }

    async fn lookup(&self, from: Date, to: Date) -> laravel::Result<BalanceLookup> {
        let ids: Vec<_> = std::iter::once(self.account.id)
            .chain(self.mortgage.as_ref().map(|(loan, _)| loan.id))
            .collect();

        BalanceLookup::for_accounts(&ids, from, to).await
    }

    /// The balance, invested amount and linked mortgage on `day`, which ends at `at`, each with its equivalent in the
    /// user's currency when that isn't the account's (`balancePointAt`), and the balance alone.
    async fn point_at(
        &self,
        lookup: &BalanceLookup,
        day: Date,
        at: Timestamp,
        rates: &mut ExchangeRates,
    ) -> laravel::Result<(i64, Point)> {
        let currency = self.account.currency_code.as_str();
        let value = lookup.balance_at(self.account.id, day);
        let mut point = Point::new();
        point.insert("timestamp".into(), json!(unix_seconds(at)));
        point.insert("value".into(), json!(value));

        if self.account.r#type.supports_invested_amount() {
            let invested = lookup.invested_amount_at(self.account.id, day);
            point.insert("invested_amount".into(), json!(invested));
            // PHP converts the invested amount from the user's currency into the account's: it
            // reads the amount as recorded in the user's currency.
            if let (Some(display), Some(invested)) = (&self.display_currency, invested) {
                let converted = rates.convert(display, currency, invested, day).await?;
                point.insert("display_invested_amount".into(), json!(converted));
            }
        }

        if let Some((loan, _)) = &self.mortgage {
            let balance = lookup.balance_at(loan.id, day);
            self.insert_mortgage(&mut point, balance, day, rates).await?;
        }

        if let Some(display) = &self.display_currency {
            let converted = rates.convert(currency, display, value, day).await?;
            point.insert("display_value".into(), json!(converted));
        }

        Ok((value, point))
    }

    /// `mortgage_balance` in the property's currency and, when the user's differs,
    /// `display_mortgage_balance` in theirs.
    async fn insert_mortgage(
        &self,
        point: &mut Point,
        balance: i64,
        day: Date,
        rates: &mut ExchangeRates,
    ) -> laravel::Result<()> {
        let Some((loan, _)) = &self.mortgage else {
            return Ok(());
        };

        let in_account_currency = rates
            .convert(&loan.currency_code, &self.account.currency_code, balance, day)
            .await?;
        point.insert("mortgage_balance".into(), json!(in_account_currency));

        if let Some(display) = &self.display_currency {
            let in_display_currency = rates.convert(&loan.currency_code, display, balance, day).await?;
            point.insert("display_mortgage_balance".into(), json!(in_display_currency));
        }

        Ok(())
    }

    /// The loan's amortization schedule for the months after the owner's current one
    /// (`loanProjection`).
    async fn loan_projection(
        &self,
        today: Date,
        app_today: Date,
        rates: &mut ExchangeRates,
    ) -> laravel::Result<Vec<Point>> {
        let Some(detail) = self.account.loan_detail().first().await? else {
            return Ok(Vec::new());
        };

        let mut points = Vec::new();
        for (key, balance) in loan_amortization::projection(&detail, today, MONTHS_PROJECTED).await? {
            let projected = month_end_of(&key, app_today);
            if projected < today {
                continue;
            }

            points.push(self.projected_point(projected, balance, today, rates).await?);
        }

        Ok(points)
    }

    /// The market value grown at the revaluation rate from the last recorded month, beside the
    /// linked mortgage's schedule (`realEstateProjection`).
    async fn real_estate_projection(
        &self,
        base_value: i64,
        today: Date,
        rates: &mut ExchangeRates,
    ) -> laravel::Result<Vec<Point>> {
        let revaluation = self
            .real_estate
            .as_ref()
            .and_then(|detail| detail.revaluation_percentage.as_ref())
            .and_then(|rate| rate.to_f64())
            .unwrap_or(0.0);
        let mortgage_terms = self.mortgage.as_ref().and_then(|(_, terms)| terms.as_ref());
        if revaluation == 0.0 && mortgage_terms.is_none() {
            return Ok(Vec::new());
        }

        let monthly_rate = revaluation / 12.0 / 100.0;
        let mortgage_projection = match mortgage_terms {
            Some(terms) => loan_amortization::projection(terms, today, MONTHS_PROJECTED).await?,
            None => Default::default(),
        };

        let mut projected = Vec::new();
        for month in 1..=MONTHS_PROJECTED {
            let month_end = today.saturating_add(month.months()).last_of_month();
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                reason = "PHP's (int) round() of a minor-unit amount"
            )]
            let value = round_half_away(base_value as f64 * (1.0 + monthly_rate).powf(month as f64)) as i64;
            let mut point = self.projected_point(month_end, value, today, rates).await?;

            if let Some(balance) = mortgage_projection.get(&year_month(month_end)) {
                self.insert_mortgage(&mut point, *balance, month_end, rates).await?;
            }
            projected.push(point);
        }

        Ok(projected)
    }

    /// A projected month, its display value converted at today's rate: there is none yet for a
    /// day that hasn't come (`projectedPoint`).
    async fn projected_point(
        &self,
        month_end: Date,
        value: i64,
        today: Date,
        rates: &mut ExchangeRates,
    ) -> laravel::Result<Point> {
        let mut point = Point::new();
        point.insert("month".into(), json!(year_month(month_end)));
        point.insert("timestamp".into(), json!(utc(end_of_day(month_end)).as_second()));
        point.insert("value".into(), json!(value));
        point.insert("projected".into(), json!(true));

        if let Some(display) = &self.display_currency {
            let converted = rates
                .convert(&self.account.currency_code, display, value, today)
                .await?;
            point.insert("display_value".into(), json!(converted));
        }

        Ok(point)
    }

    fn response(&self, points: Vec<Point>) -> Value {
        let mut response = json!({
            "data": points,
            "account": {
                "id": self.account.id,
                "name": self.account.name,
                "type": self.account.r#type.as_str(),
                "currency_code": self.account.currency_code,
            },
        });
        if let Some(display) = &self.display_currency {
            response["display_currency_code"] = json!(display);
        }

        response
    }
}

/// The month end `Carbon::createFromFormat('Y-m', $yearMonth)->endOfMonth()` gives: the missing
/// day is the app's current one, so on the 31st a 30-day month overflows into the next one
/// (`2026-04` on 31 January reads as 1 May, and ends on 31 May).
fn month_end_of(year_month: &str, app_today: Date) -> Date {
    let (year, month) = year_month.split_once('-').expect("a Y-m key");
    let first = date(year.parse().expect("a Y-m key"), month.parse().expect("a Y-m key"), 1);

    first
        .saturating_add(i64::from(app_today.day() - 1).days())
        .last_of_month()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_without_the_current_day_overflows_as_carbon_does() {
        assert_eq!(month_end_of("2026-02", date(2026, 1, 31)), date(2026, 3, 31));
        assert_eq!(month_end_of("2026-04", date(2026, 1, 31)), date(2026, 5, 31));
        assert_eq!(month_end_of("2026-04", date(2026, 1, 30)), date(2026, 4, 30));
        assert_eq!(month_end_of("2026-02", date(2026, 1, 15)), date(2026, 2, 28));
    }
}
