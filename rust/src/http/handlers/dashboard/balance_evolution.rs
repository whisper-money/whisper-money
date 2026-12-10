//! One account's balance over a range, for its chart: monthly, with the months ahead projected for
//! a loan or a property, or daily.

use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime, date};
use serde_json::{Map, Value, json};

use super::Range;
use crate::enums::AccountType;
use crate::models::{Account, LoanDetail, User};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::loan_amortization;
use crate::support::dates::{days_between, end_of_day, month_ends, utc};
use crate::support::money::php_round;

const MONTHS_PROJECTED: i64 = 12;

/// What every point is read with: the account, a property's linked mortgage, the user's currency
/// when it isn't the account's, and the balances.
struct Chart {
    account: Account,
    mortgage: Option<Account>,
    display_currency: Option<String>,
    lookup: BalanceLookup,
    rates: ExchangeRates,
}

/// The balance at the end of each month of the range, then, for a loan or a property, the next
/// twelve months projected from the owner's today.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/account/{account}/balance-evolution partial
pub async fn monthly(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (start, end) = authorized_range(&user, &account, &range)?;
    let mut chart = Chart::load(&user, account, start.first_of_month(), end).await?;

    let mut points = Vec::new();
    for month_end in month_ends(start, end) {
        let mut point = Map::new();
        point.insert("month".into(), json!(month_end.strftime("%Y-%m").to_string()));
        point.extend(chart.point_at(end_of_day(month_end)).await?);
        points.push(point);
    }

    let today = user.local_today();
    let projected = match chart.account.r#type {
        AccountType::Loan => chart.loan_projection(today).await?,
        AccountType::RealEstate => chart.real_estate_projection(&points, today).await?,
        _ => Vec::new(),
    };
    points.extend(projected);

    Ok(Json(chart.response(points)))
}

/// The balance at the end of every day of the range.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/account/{account}/daily-balance-evolution partial
pub async fn daily(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (start, end) = authorized_range(&user, &account, &range)?;
    let mut chart = Chart::load(&user, account, start, end).await?;

    let mut points = Vec::new();
    for day in days_between(start, end) {
        let mut point = Map::new();
        point.insert("date".into(), json!(day.to_string()));
        point.extend(chart.point_at(end_of_day(day)).await?);
        points.push(point);
    }

    Ok(Json(chart.response(points)))
}

/// Another user's account is refused before its range is validated.
fn authorized_range(user: &User, account: &Account, range: &Range) -> laravel::Result<(Date, Date)> {
    if account.user_id != user.id {
        return Err(laravel::abort(403));
    }

    range.validated()
}

impl Chart {
    async fn load(user: &User, account: Account, from: Date, to: Date) -> laravel::Result<Self> {
        let mortgage = if account.r#type == AccountType::RealEstate {
            match account.real_estate_detail().first().await? {
                Some(detail) => detail.linked_loan_account().first().await?,
                None => None,
            }
        } else {
            None
        };
        let ids: Vec<_> = std::iter::once(account.id)
            .chain(mortgage.as_ref().map(|loan| loan.id))
            .collect();
        let display_currency =
            (!account.currency_code.eq_ignore_ascii_case(&user.currency_code)).then(|| user.currency_code.clone());

        Ok(Self {
            lookup: BalanceLookup::for_accounts(&ids, from, to).await?,
            account,
            mortgage,
            display_currency,
            rates: ExchangeRates::default(),
        })
    }

    /// The balance, invested amount and linked mortgage at `at`, each with its equivalent in the
    /// user's currency when that isn't the account's (`balancePointAt`).
    async fn point_at(&mut self, at: DateTime) -> laravel::Result<Map<String, Value>> {
        let day = at.date();
        let value = self.lookup.balance_at(self.account.id, day);
        let mut point = Map::new();
        point.insert("timestamp".into(), json!(utc(at).as_second()));
        point.insert("value".into(), json!(value));

        if self.account.r#type.supports_invested_amount() {
            let invested = self.lookup.invested_amount_at(self.account.id, day);
            point.insert("invested_amount".into(), json!(invested));
            // PHP converts the invested amount from the user's currency into the account's: it
            // reads the amount as recorded in the user's currency.
            if let (Some(display), Some(invested)) = (self.display_currency.clone(), invested) {
                let converted = self
                    .rates
                    .convert(&display, &self.account.currency_code, invested, day)
                    .await?;
                point.insert("display_invested_amount".into(), json!(converted));
            }
        }

        if let Some(mortgage) = &self.mortgage {
            let balance = self.lookup.balance_at(mortgage.id, day);
            let (loan_currency, account_currency) =
                (mortgage.currency_code.clone(), self.account.currency_code.clone());
            self.insert_mortgage(&mut point, &loan_currency, &account_currency, balance, day)
                .await?;
        }

        if let Some(display) = self.display_currency.clone() {
            let currency = self.account.currency_code.clone();
            let converted = self.rates.convert(&currency, &display, value, day).await?;
            point.insert("display_value".into(), json!(converted));
        }

        Ok(point)
    }

    /// `mortgage_balance` in the property's currency and, when the user's differs,
    /// `display_mortgage_balance` in theirs.
    async fn insert_mortgage(
        &mut self,
        point: &mut Map<String, Value>,
        loan_currency: &str,
        account_currency: &str,
        balance: i64,
        day: Date,
    ) -> laravel::Result<()> {
        let in_account_currency = self
            .rates
            .convert(loan_currency, account_currency, balance, day)
            .await?;
        point.insert("mortgage_balance".into(), json!(in_account_currency));

        if let Some(display) = self.display_currency.clone() {
            let in_display_currency = self.rates.convert(loan_currency, &display, balance, day).await?;
            point.insert("display_mortgage_balance".into(), json!(in_display_currency));
        }

        Ok(())
    }

    /// The loan's amortization schedule for the months after the owner's current one
    /// (`loanProjection`).
    async fn loan_projection(&mut self, today: Date) -> laravel::Result<Vec<Map<String, Value>>> {
        let Some(detail) = self.account.loan_detail().first().await? else {
            return Ok(Vec::new());
        };

        let mut points = Vec::new();
        for (year_month, balance) in loan_amortization::projection(&detail, today, MONTHS_PROJECTED).await? {
            let projected = month_end_of(&year_month);
            if projected < today {
                continue;
            }

            points.push(self.projected_point(projected, balance, today).await?);
        }

        Ok(points)
    }

    /// The market value grown at the revaluation rate from the last historical point, beside the
    /// linked mortgage's schedule (`realEstateProjection`).
    async fn real_estate_projection(
        &mut self,
        points: &[Map<String, Value>],
        today: Date,
    ) -> laravel::Result<Vec<Map<String, Value>>> {
        let revaluation: f64 = match self.account.real_estate_detail().first().await? {
            Some(detail) => detail.revaluation_percentage.map_or(0.0, |rate| {
                rate.to_string().parse().expect("a decimal reads as a float")
            }),
            None => 0.0,
        };
        let mortgage_detail: Option<LoanDetail> = match &self.mortgage {
            Some(mortgage) => mortgage.loan_detail().first().await?,
            None => None,
        };
        if revaluation == 0.0 && mortgage_detail.is_none() {
            return Ok(Vec::new());
        }

        let base_value = points
            .last()
            .and_then(|point| point.get("value"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let monthly_rate = revaluation / 12.0 / 100.0;
        let mortgage_projection = match &mortgage_detail {
            Some(detail) => loan_amortization::projection(detail, today, MONTHS_PROJECTED).await?,
            None => Default::default(),
        };

        let mut projected = Vec::new();
        for month in 1..=MONTHS_PROJECTED {
            let date = today.saturating_add(month.months()).last_of_month();
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                reason = "PHP's (int) round() of a minor-unit amount"
            )]
            let value = php_round(base_value as f64 * (1.0 + monthly_rate).powf(month as f64)) as i64;
            let mut point = self.projected_point(date, value, today).await?;

            let key = date.strftime("%Y-%m").to_string();
            if let (Some(balance), Some(mortgage)) = (mortgage_projection.get(&key), &self.mortgage) {
                let (loan_currency, account_currency) =
                    (mortgage.currency_code.clone(), self.account.currency_code.clone());
                self.insert_mortgage(&mut point, &loan_currency, &account_currency, *balance, date)
                    .await?;
            }
            projected.push(point);
        }

        Ok(projected)
    }

    /// A projected month, its display value converted at today's rate: there is none yet for a
    /// day that hasn't come (`projectedPoint`).
    async fn projected_point(
        &mut self,
        month_end: Date,
        value: i64,
        today: Date,
    ) -> laravel::Result<Map<String, Value>> {
        let mut point = Map::new();
        point.insert("month".into(), json!(month_end.strftime("%Y-%m").to_string()));
        point.insert("timestamp".into(), json!(utc(end_of_day(month_end)).as_second()));
        point.insert("value".into(), json!(value));
        point.insert("projected".into(), json!(true));

        if let Some(display) = self.display_currency.clone() {
            let currency = self.account.currency_code.clone();
            let converted = self.rates.convert(&currency, &display, value, today).await?;
            point.insert("display_value".into(), json!(converted));
        }

        Ok(point)
    }

    fn response(&self, points: Vec<Map<String, Value>>) -> Value {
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
/// day is taken from the current date, so on the 31st a 30-day month overflows into the next one
/// (`2025-04` on 31 January reads as 1 May, and ends on 31 May).
fn month_end_of(year_month: &str) -> Date {
    let (year, month) = year_month.split_once('-').expect("a Y-m key");
    let first = date(year.parse().expect("a Y-m key"), month.parse().expect("a Y-m key"), 1);
    let today = laravel::now().date();

    first.saturating_add(i64::from(today.day() - 1).days()).last_of_month()
}
