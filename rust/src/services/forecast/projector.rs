//! `App\Services\Forecast\ForecastProjector` with `MonthAccumulator` and the data it reads
//! (`Data\ProjectionInput`, `ProjectionAccount`, `MonthlyEstimate`, `CalendarMonth`).
//!
//! Projects each account's balance day by day from its opening balance, and sums them into a
//! total, month by month. Each day takes that day's occurrences and its share of the month's
//! estimates (in the start month, of what is left of them over the days left): an income estimate
//! lands whole on its day, a spend estimate is spread by its day profile, or evenly without one; a
//! transfer moves money between two accounts, leaving the total untouched. An account with a yearly
//! rate grows by a twelfth of it on the close of every whole month; one with a balance trend grows
//! by the trend's slope instead, plus the return the trend implies on money the plan moves in or out
//! on top of it, and its band widens by the trend's. All in integer minor units,
//! as the page's client engine (`resources/js/lib/forecast/project.ts`) does. Exact while amounts
//! times a profile's total weight (or times a rate in basis points) stay below 2^53, PHP's limit
//! too: past `PHP_INT_MAX` PHP turns the product into a float, where Rust would overflow.

use std::collections::HashMap;

use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::enums::ForecastEstimateKind;
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::occurrences::Occurrence;

/// An account the forecast projects: the balance it starts from (at the start of the first day),
/// its yearly growth in basis points, the balance its owner wants to keep, and the balance trend
/// that replaces the rate for an account with only a balance history.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionAccount {
    pub id: String,
    pub opening_balance: i64,
    #[serde(default)]
    pub annual_rate_bps: Option<i64>,
    #[serde(default)]
    pub minimum_balance: Option<i64>,
    #[serde(default)]
    pub trend_slope: Option<i64>,
    #[serde(default)]
    pub trend_band: Option<i64>,
}

/// Money a parent category is expected to move on an account in a `Y-m` month beyond its concrete
/// lines, in positive minor units. Income lands as one lump on `day`; spend follows `profile`, the
/// weight of each day of the month (the 1st first), the days a short month lacks falling on its
/// last day. With neither, or no weight left on the days covered, it is spread evenly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyEstimate {
    pub account_id: String,
    pub month: String,
    pub amount: i64,
    #[serde(default)]
    pub kind: ForecastEstimateKind,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub day: Option<i64>,
    #[serde(default)]
    pub profile: Option<Vec<i64>>,
}

impl MonthlyEstimate {
    /// A spend estimate spread evenly, as `new MonthlyEstimate($account, $month, $amount)`.
    #[must_use]
    pub fn expense(account_id: &str, month: &str, amount: i64) -> Self {
        Self {
            account_id: account_id.to_owned(),
            month: month.to_owned(),
            amount,
            kind: ForecastEstimateKind::Expense,
            category_id: None,
            day: None,
            profile: None,
        }
    }

    #[must_use]
    pub fn is_income(&self) -> bool {
        self.kind == ForecastEstimateKind::Income
    }
}

/// Everything the projector works from: the projection covers `start_date`'s month and the
/// `horizon_months - 1` months after it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionInput {
    pub accounts: Vec<ProjectionAccount>,
    pub occurrences: Vec<Occurrence>,
    #[serde(default)]
    pub estimates: Vec<MonthlyEstimate>,
    pub start_date: Date,
    pub horizon_months: i32,
}

/// One projected month (`MonthAccumulator::toArray()`). `min` is the lowest end-of-day balance and
/// `close` the last one; `income` and `expenses` leave transfers out and include the estimates,
/// which `estimated_income` and `estimated` report on their own. `band` is the uncertainty of the
/// estimates plus the trend's; `pessimistic_min` is the minimum less the estimates' band alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectedMonth {
    pub month: String,
    pub min: i64,
    pub min_date: Option<Date>,
    pub close: i64,
    pub income: i64,
    pub expenses: i64,
    pub transfers: i64,
    pub growth: i64,
    pub estimated: i64,
    pub estimated_income: i64,
    pub band: i64,
    pub pessimistic_min: i64,
}

/// One account's projected months.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProjection {
    pub account_id: String,
    pub minimum_balance: Option<i64>,
    pub months: Vec<ProjectedMonth>,
}

/// What [`project`] returns: each account's months, and their total.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Projection {
    pub accounts: Vec<AccountProjection>,
    pub total: Vec<ProjectedMonth>,
}

/// A month of a projection, from `first_day` (the start date in the first month, the 1st after).
struct CalendarMonth {
    key: String,
    start: Date,
    first_day: i8,
    last_day: i8,
}

impl CalendarMonth {
    fn starting_on(date: Date) -> Self {
        Self {
            key: month_key(date),
            start: date,
            first_day: date.day(),
            last_day: date.days_in_month(),
        }
    }

    const fn is_whole(&self) -> bool {
        self.first_day == 1
    }

    fn days(&self) -> impl Iterator<Item = (i8, Date)> + '_ {
        (self.first_day..=self.last_day).map(|day| {
            let date = self.start.with().day(day).build().expect("a day of the month");
            (day, date)
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Flow {
    income: i64,
    expenses: i64,
    transfers: i64,
}

/// The 40% of the estimated spend and 10% of the estimated income the band is made of.
const EXPENSE_BAND_NUMERATOR: i64 = 2;
const EXPENSE_BAND_DENOMINATOR: i64 = 5;
const INCOME_BAND_DENOMINATOR: i64 = 10;

/// Builds one projected month day by day.
#[derive(Default)]
struct MonthAccumulator {
    month: String,
    min: Option<(i64, Date)>,
    close: i64,
    income: i64,
    concrete_expenses: i64,
    transfers: i64,
    growth: i64,
    estimated: i64,
    estimated_income: i64,
    trend_band: i64,
    /// The end-of-day balance of each day, in order.
    balances: Vec<(Date, i64)>,
}

impl MonthAccumulator {
    fn new(month: &str) -> Self {
        Self {
            month: month.to_owned(),
            ..Self::default()
        }
    }

    fn observe(&mut self, date: Date, balance: i64) {
        self.balances.push((date, balance));
        self.close = balance;

        if self.min.is_none_or(|(min, _)| balance < min) {
            self.min = Some((balance, date));
        }
    }

    fn add_flow(&mut self, flow: Option<&Flow>) -> i64 {
        let Some(flow) = flow else { return 0 };
        self.income += flow.income;
        self.concrete_expenses += flow.expenses;
        self.transfers += flow.transfers;

        flow.income - flow.expenses + flow.transfers
    }

    fn absorb_flows(&mut self, other: &Self) {
        self.income += other.income;
        self.concrete_expenses += other.concrete_expenses;
        self.transfers += other.transfers;
        self.growth += other.growth;
        self.estimated += other.estimated;
        self.estimated_income += other.estimated_income;
        self.trend_band += other.trend_band;
    }

    fn add_estimate(&mut self, kind: ForecastEstimateKind, amount: i64) {
        if kind == ForecastEstimateKind::Income {
            self.estimated_income += amount;
        } else {
            self.estimated += amount;
        }
    }

    const fn estimate_band(&self) -> i64 {
        self.estimated * EXPENSE_BAND_NUMERATOR / EXPENSE_BAND_DENOMINATOR
            + self.estimated_income / INCOME_BAND_DENOMINATOR
    }

    fn to_month(&self) -> ProjectedMonth {
        let (min, min_date) = self.min.map_or((self.close, None), |(min, date)| (min, Some(date)));

        ProjectedMonth {
            month: self.month.clone(),
            min,
            min_date,
            close: self.close,
            income: self.income + self.estimated_income,
            expenses: self.concrete_expenses + self.estimated,
            transfers: self.transfers,
            growth: self.growth,
            estimated: self.estimated,
            estimated_income: self.estimated_income,
            band: self.estimate_band() + self.trend_band,
            pessimistic_min: min - self.estimate_band(),
        }
    }
}

/// The band put around an estimate of `amount` on its own: what a month's accumulator reports
/// after `addEstimate()` and nothing else.
#[must_use]
pub fn band_of_estimate(kind: ForecastEstimateKind, amount: i64) -> i64 {
    let mut month = MonthAccumulator::new("");
    month.add_estimate(kind, amount);

    month.estimate_band()
}

type FlowsByDate = HashMap<Date, Flow>;

/// Each account's projected months and their total.
#[must_use]
pub fn project(input: &ProjectionInput) -> Projection {
    let months: Vec<CalendarMonth> = (0..input.horizon_months)
        .map(|offset| {
            CalendarMonth::starting_on(if offset == 0 {
                input.start_date
            } else {
                month_start(input.start_date, offset)
            })
        })
        .collect();
    let flows = flows_by_account(&input.occurrences);
    let estimates = estimates_by_account(&input.estimates);
    let none = HashMap::new();
    let per_account: Vec<Vec<MonthAccumulator>> = input
        .accounts
        .iter()
        .map(|account| {
            project_account(
                account,
                &months,
                flows.get(account.id.as_str()).unwrap_or(&none),
                estimates.get(account.id.as_str()),
            )
        })
        .collect();

    Projection {
        accounts: input
            .accounts
            .iter()
            .zip(&per_account)
            .map(|(account, accumulators)| AccountProjection {
                account_id: account.id.clone(),
                minimum_balance: account.minimum_balance,
                months: accumulators.iter().map(MonthAccumulator::to_month).collect(),
            })
            .collect(),
        total: total(&months, &per_account)
            .iter()
            .map(MonthAccumulator::to_month)
            .collect(),
    }
}

fn project_account(
    account: &ProjectionAccount,
    months: &[CalendarMonth],
    flows: &FlowsByDate,
    estimates: Option<&HashMap<&str, Vec<&MonthlyEstimate>>>,
) -> Vec<MonthAccumulator> {
    let mut balance = account.opening_balance;
    let mut trend_line = account.opening_balance;

    months
        .iter()
        .map(|month| {
            let month_estimates = estimates
                .and_then(|by_month| by_month.get(month.key.as_str()))
                .map_or(&[][..], Vec::as_slice);
            let accumulator = project_month(account, month, balance, trend_line, flows, month_estimates);
            balance = accumulator.close;
            if month.is_whole() {
                trend_line += account.trend_slope.unwrap_or(0);
            }
            accumulator
        })
        .collect()
}

/// `trend_line` is where the account's trend alone would have it at the start of the month.
fn project_month(
    account: &ProjectionAccount,
    month: &CalendarMonth,
    mut balance: i64,
    trend_line: i64,
    flows: &FlowsByDate,
    estimates: &[&MonthlyEstimate],
) -> MonthAccumulator {
    let mut accumulator = MonthAccumulator::new(&month.key);
    let estimated = estimated_by_day(month, estimates, &mut accumulator);

    for (day, date) in month.days() {
        balance += accumulator.add_flow(flows.get(&date));
        balance += estimated.get(&day).copied().unwrap_or(0);

        if day == month.last_day && month.is_whole() {
            accumulator.growth = monthly_growth(balance, trend_line, account);
            accumulator.trend_band = account.trend_band.unwrap_or(0);
            balance += accumulator.growth;
        }

        accumulator.observe(date, balance);
    }

    accumulator
}

/// A twelfth of the account's yearly rate, truncated; or, for an account with a balance trend, the
/// trend plus what the money planned in or out on top of it earns.
fn monthly_growth(balance: i64, trend_line: i64, account: &ProjectionAccount) -> i64 {
    account.trend_slope.map_or_else(
        || balance * account.annual_rate_bps.unwrap_or(0) / 120_000,
        |slope| slope + trend_return(balance - trend_line, trend_line, slope),
    )
}

/// What money above (or below) the trend line earns in a month: the return the trend implies, its
/// slope over where the line stands, truncated. A flat or falling trend, or a line at or below
/// zero, implies none.
const fn trend_return(above_trend: i64, trend_line: i64, slope: i64) -> i64 {
    if slope <= 0 || trend_line <= 0 {
        return 0;
    }

    above_trend * slope / trend_line
}

/// What the month's estimates change the balance by on each day it covers, recording their
/// totals on the month. A month never expects less than nothing from an estimate.
fn estimated_by_day(
    month: &CalendarMonth,
    estimates: &[&MonthlyEstimate],
    accumulator: &mut MonthAccumulator,
) -> HashMap<i8, i64> {
    let mut by_day = HashMap::new();

    for estimate in estimates {
        let amount = estimate.amount.max(0);
        let sign = if estimate.is_income() { 1 } else { -1 };
        accumulator.add_estimate(estimate.kind, amount);

        for (day, share) in spread(amount, &weights(estimate, month)) {
            *by_day.entry(day).or_insert(0) += sign * share;
        }
    }

    by_day
}

/// How an estimate weighs each day the month covers: all on its day for a lump, by its profile
/// otherwise, evenly when that leaves no weight.
fn weights(estimate: &MonthlyEstimate, month: &CalendarMonth) -> Vec<(i8, i64)> {
    if let Some(day) = estimate.day {
        let day = day.min(i64::from(month.last_day)).max(i64::from(month.first_day));
        return vec![(i8::try_from(day).expect("a day of the month"), 1)];
    }

    let days = month.first_day..=month.last_day;
    let weights: Vec<(i8, i64)> = days
        .clone()
        .map(|day| {
            let weight = estimate
                .profile
                .as_deref()
                .map_or(1, |profile| profile_weight(profile, day, month.last_day));
            (day, weight)
        })
        .collect();

    if weights.iter().map(|(_, weight)| weight).sum::<i64>() > 0 {
        weights
    } else {
        days.map(|day| (day, 1)).collect()
    }
}

/// A day's profile weight; the month's last day also takes the days a short month lacks.
fn profile_weight(profile: &[i64], day: i8, last_day: i8) -> i64 {
    let index = usize::try_from(day - 1).expect("a day of the month");
    if day < last_day {
        return profile.get(index).copied().unwrap_or(0).max(0);
    }

    profile.iter().skip(index).map(|weight| (*weight).max(0)).sum()
}

/// The amount split by the weights: the running total is floored each day, so the shares are
/// whole and add up exactly.
fn spread(amount: i64, weights: &[(i8, i64)]) -> Vec<(i8, i64)> {
    let total: i64 = weights.iter().map(|(_, weight)| weight).sum();
    let mut running = 0;

    weights
        .iter()
        .map(|(day, weight)| {
            let before = running;
            running += weight;
            (*day, amount * running / total - amount * before / total)
        })
        .collect()
}

/// Each account's concrete flows by day: a transfer counts on both its accounts.
fn flows_by_account(occurrences: &[Occurrence]) -> HashMap<&str, FlowsByDate> {
    let mut flows: HashMap<&str, FlowsByDate> = HashMap::new();

    for occurrence in occurrences {
        let flow = flows
            .entry(occurrence.account_id.as_str())
            .or_default()
            .entry(occurrence.date)
            .or_default();
        if occurrence.is_transfer() {
            flow.transfers += occurrence.amount;
        } else if occurrence.amount >= 0 {
            flow.income += occurrence.amount;
        } else {
            flow.expenses += occurrence.amount.abs();
        }

        if let Some(destination) = &occurrence.destination_account_id {
            flows
                .entry(destination.as_str())
                .or_default()
                .entry(occurrence.date)
                .or_default()
                .transfers -= occurrence.amount;
        }
    }

    flows
}

fn estimates_by_account(estimates: &[MonthlyEstimate]) -> HashMap<&str, HashMap<&str, Vec<&MonthlyEstimate>>> {
    let mut by_account: HashMap<&str, HashMap<&str, Vec<&MonthlyEstimate>>> = HashMap::new();

    for estimate in estimates {
        by_account
            .entry(estimate.account_id.as_str())
            .or_default()
            .entry(estimate.month.as_str())
            .or_default()
            .push(estimate);
    }

    by_account
}

/// The months of every account together: flows add up, and the minimum is read from the summed
/// daily balances, since a total's minimum is not the sum of minimums.
fn total(months: &[CalendarMonth], per_account: &[Vec<MonthAccumulator>]) -> Vec<MonthAccumulator> {
    months
        .iter()
        .enumerate()
        .map(|(index, month)| {
            let mut total = MonthAccumulator::new(&month.key);
            let mut balances: Vec<(Date, i64)> = Vec::new();

            // Every account covers the same days of the month, so their balances add up by position.
            for accumulators in per_account {
                let accumulator = &accumulators[index];
                total.absorb_flows(accumulator);

                for (position, (date, balance)) in accumulator.balances.iter().enumerate() {
                    match balances.get_mut(position) {
                        Some((_, sum)) => *sum += balance,
                        None => balances.push((*date, *balance)),
                    }
                }
            }

            for (date, balance) in balances {
                total.observe(date, balance);
            }

            total
        })
        .collect()
}
