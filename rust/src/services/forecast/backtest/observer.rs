//! `ForecastBacktester`: builds a user's forecast as it would have been at each cut-off, from what
//! was known then, and sets it next to what really happened, along with two baselines: the
//! balance staying flat, and the balance moving by the average net flow of the three complete
//! months before the cut-off.
//!
//! A cut-off is the first day of a month and the forecast starts on it: that day's balance is its
//! opening, and the months after it are compared at their close (the month of the cut-off itself
//! is the first). Only accounts whose balance was known for the three complete months before the
//! cut-off are measured, so a forecast is never judged on months it had nothing to learn from.
//! What really happened is the balance the app knows at each month end, the last one recorded on
//! or before it. Liquid accounts are measured one by one; the all-accounts total adds up every
//! measured account in the user's currency (nothing is converted, so the backtest never reads
//! exchange rates). Income and spend are compared per row the forecast had (an account's parent
//! category, or its "Other" row) and per account, month by month, over the same money the
//! estimates learn from (transfers between the user's own accounts left out).
//!
//! Read only: it writes nothing, and what it returns tells no user apart.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::str::Uuid;
use laravel::time::civil::Date;

use super::{Observation, series};
use crate::enums::ForecastEstimateKind;
use crate::models::{Account, User};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::forecast::accounts::is_liquid;
use crate::services::forecast::calendar::{horizon_end, month_key, month_start};
use crate::services::forecast::estimates::{CategoryEstimate, side_of};
use crate::services::forecast::projector::{ProjectedMonth, band_of_estimate, project};
use crate::services::forecast::transfers::pair;
use crate::services::forecast::{history, plan};
use crate::support::money::to_minor;

/// Months after the cut-off each forecast is measured at.
const HORIZONS: [i32; 3] = [1, 3, 6];

/// Months the net-flow baseline averages.
const AVERAGE_MONTHS: i32 = 3;

/// Balances smaller than this (in major units) are too small for a percentage.
const BALANCE_FLOOR: f64 = 100.0;

/// Monthly flows smaller than this (in major units) are too small for a percentage: the size
/// under which a category folds into "Other".
const FLOW_FLOOR: f64 = 30.0;

/// Horizons by cut-off (the first day of a month), oldest first.
pub type Cutoffs = BTreeMap<Date, Vec<i32>>;

/// What was forecast and what really moved, by row (a parent category, none for "Other") and
/// `Y-m` month.
type ByRow = HashMap<Option<Uuid>, HashMap<String, i64>>;

/// [`ByRow`] by account and side.
#[derive(Default)]
struct Flows(HashMap<Uuid, HashMap<ForecastEstimateKind, ByRow>>);

impl Flows {
    /// Adds `amount` to the account's `side`, `row` and `month`.
    fn add(&mut self, account_id: Uuid, side: ForecastEstimateKind, row: Option<Uuid>, month: String, amount: i64) {
        *self
            .0
            .entry(account_id)
            .or_default()
            .entry(side)
            .or_default()
            .entry(row)
            .or_default()
            .entry(month)
            .or_default() += amount;
    }

    fn of(&self, account_id: Uuid, side: ForecastEstimateKind) -> Option<&ByRow> {
        self.0.get(&account_id)?.get(&side)
    }
}

/// The first day of each month a forecast is built at: for each horizon, the latest `per_horizon`
/// months that already have that many complete months after them, with the horizons measured at
/// it. Oldest first.
#[must_use]
pub fn cutoffs(today: Date, per_horizon: i32) -> Cutoffs {
    let mut cutoffs = Cutoffs::new();
    for horizon in HORIZONS {
        for index in 0..per_horizon {
            cutoffs
                .entry(month_start(today, -horizon - index))
                .or_default()
                .push(horizon);
        }
    }

    cutoffs
}

/// The day the net-flow baseline averages from: the last day before its first month.
fn average_from(cutoff: Date) -> Date {
    month_start(cutoff, -AVERAGE_MONTHS).yesterday().unwrap_or(Date::MIN)
}

/// One user's observations in one space, at every cut-off.
///
/// # Errors
///
/// Fails when anything the forecast or the actuals read can't be read.
pub async fn observe(
    user: &User,
    space_id: Uuid,
    cutoffs: &Cutoffs,
    actuals_end: Date,
) -> laravel::Result<Vec<Observation>> {
    let settings = plan::settings(user.id, space_id).await?;
    let included = plan::included(user.id, space_id, &settings).await?;
    let Some(first) = cutoffs.keys().next().copied() else {
        return Ok(Vec::new());
    };
    if included.is_empty() {
        return Ok(Vec::new());
    }

    let ids: Vec<Uuid> = included.iter().map(|account| account.id).collect();
    let mut lookup = BalanceLookup::for_accounts(&ids, average_from(first), actuals_end).await?;
    let flows = actual_flows(user, space_id, &included, first, actuals_end).await?;
    let mut observations = Vec::new();

    for (cutoff, horizons) in cutoffs {
        // Only accounts known for the whole three months the estimates learn from.
        let mut measured = Vec::new();
        for account in &included {
            if lookup.has_history_on(account.id, average_from(*cutoff)).await? {
                measured.push(account.clone());
            }
        }
        if !measured.is_empty() {
            observations.extend(observe_cutoff(user, space_id, &measured, &lookup, &flows, *cutoff, horizons).await?);
        }
    }

    Ok(observations)
}

async fn observe_cutoff(
    user: &User,
    space_id: Uuid,
    measured: &[Account],
    lookup: &BalanceLookup,
    flows: &Flows,
    cutoff: Date,
    horizons: &[i32],
) -> laravel::Result<Vec<Observation>> {
    let ids: Vec<Uuid> = measured.iter().map(|account| account.id).collect();
    let longest = horizons.iter().copied().max().unwrap_or(1);
    let forecast = Box::pin(plan::build(user, space_id, Some(&ids), longest, cutoff)).await?;
    let months: HashMap<String, Vec<ProjectedMonth>> = project(&forecast.input)
        .accounts
        .into_iter()
        .map(|account| (account.account_id, account.months))
        .collect();

    let mut observations = balance_observations(user, measured, &months, lookup, cutoff, horizons);
    observations.extend(flow_observations(
        measured,
        &forecast.category_estimates,
        flows,
        cutoff,
        horizons,
    ));

    Ok(observations)
}

/// Forecast, actual and band summed over the measured accounts, by account series and horizon.
type Totals = HashMap<&'static str, BTreeMap<i32, (i64, i64, Option<i64>)>>;

/// A forecast figure and its band, or a baseline's figure.
type Figure = (&'static str, i64, Option<i64>);

#[allow(clippy::cast_sign_loss, reason = "a horizon is at least 1")]
fn balance_observations(
    user: &User,
    measured: &[Account],
    months: &HashMap<String, Vec<ProjectedMonth>>,
    lookup: &BalanceLookup,
    cutoff: Date,
    horizons: &[i32],
) -> Vec<Observation> {
    let mut observations = Vec::new();
    let mut totals: Totals = HashMap::new();

    for account in measured {
        let opening = lookup.balance_at(account.id, cutoff);
        let net_flow = average_net_flow(lookup, account.id, cutoff);
        let in_total = account.currency_code.eq_ignore_ascii_case(&user.currency_code);
        let floor = to_minor(BALANCE_FLOOR, &account.currency_code);

        for &horizon in horizons {
            let Some(month) = months
                .get(&account.id.to_string())
                .and_then(|months| months.get((horizon - 1) as usize))
            else {
                continue;
            };
            let actual = lookup.balance_at(account.id, horizon_end(cutoff, horizon));
            let figures: [Figure; 3] = [
                (series::ACCOUNT, month.close, Some(month.band)),
                (series::ACCOUNT_FLAT, opening, None),
                (series::ACCOUNT_NET_FLOW, opening + i64::from(horizon) * net_flow, None),
            ];

            for (name, forecast, band) in figures {
                if is_liquid(account.r#type) {
                    observations.push(Observation {
                        series: name,
                        horizon,
                        forecast,
                        actual,
                        band,
                        floor,
                    });
                }
                if in_total {
                    let total = totals
                        .entry(name)
                        .or_default()
                        .entry(horizon)
                        .or_insert((0, 0, band.map(|_| 0)));
                    *total = (
                        total.0 + forecast,
                        total.1 + actual,
                        band.map(|band| total.2.unwrap_or(0) + band),
                    );
                }
            }
        }
    }

    observations.extend(total_observations(
        &totals,
        to_minor(BALANCE_FLOOR, &user.currency_code),
    ));

    observations
}

fn total_observations(totals: &Totals, floor: i64) -> Vec<Observation> {
    let names = [
        (series::ACCOUNT, series::TOTAL),
        (series::ACCOUNT_FLAT, series::TOTAL_FLAT),
        (series::ACCOUNT_NET_FLOW, series::TOTAL_NET_FLOW),
    ];

    names
        .into_iter()
        .filter_map(|(account_series, total_series)| Some((total_series, totals.get(account_series)?)))
        .flat_map(|(name, by_horizon)| {
            by_horizon
                .iter()
                .map(move |(&horizon, &(forecast, actual, band))| Observation {
                    series: name,
                    horizon,
                    forecast,
                    actual,
                    band,
                    floor,
                })
        })
        .collect()
}

/// What the account's balance moved by, on average, over the complete months before the cut-off.
#[allow(clippy::cast_precision_loss, reason = "balances are far below 2^53")]
fn average_net_flow(lookup: &BalanceLookup, account_id: Uuid, cutoff: Date) -> i64 {
    let from = average_from(cutoff);
    let before = cutoff.yesterday().unwrap_or(Date::MIN);
    let moved = lookup.balance_at(account_id, before) - lookup.balance_at(account_id, from);

    crate::support::money::php_round(moved as f64 / f64::from(AVERAGE_MONTHS)) as i64
}

fn flow_observations(
    measured: &[Account],
    estimates: &[CategoryEstimate],
    flows: &Flows,
    cutoff: Date,
    horizons: &[i32],
) -> Vec<Observation> {
    let mut forecast = Flows::default();
    for estimate in estimates {
        forecast.add(
            estimate.account_id,
            estimate.kind,
            estimate.category_id,
            estimate.month.clone(),
            estimate.planned.unwrap_or(0),
        );
    }

    let none = ByRow::new();
    let mut observations = Vec::new();
    for account in measured {
        let floor = to_minor(FLOW_FLOOR, &account.currency_code);
        for side in [ForecastEstimateKind::Income, ForecastEstimateKind::Expense] {
            let rows = forecast.of(account.id, side).unwrap_or(&none);
            let actual = by_forecast_row(flows.of(account.id, side).unwrap_or(&none), rows);
            for &horizon in horizons {
                let month = month_key(month_start(cutoff, horizon - 1));
                observations.extend(month_observations(side, horizon, &month, rows, &actual, floor));
            }
        }
    }

    observations
}

/// What really moved, regrouped by the rows the forecast had: a parent category without a row of
/// its own went into "Other".
fn by_forecast_row(flows: &ByRow, rows: &ByRow) -> ByRow {
    let mut actual = ByRow::new();
    for (parent, by_month) in flows {
        let row = parent.filter(|_| rows.contains_key(parent));
        for (month, amount) in by_month {
            *actual.entry(row).or_default().entry(month.clone()).or_default() += amount;
        }
    }

    actual
}

fn month_observations(
    kind: ForecastEstimateKind,
    horizon: i32,
    month: &str,
    rows: &ByRow,
    actual: &ByRow,
    floor: i64,
) -> Vec<Observation> {
    let names = if kind == ForecastEstimateKind::Income {
        (series::INCOME_CATEGORY, series::INCOME_MONTH)
    } else {
        (series::EXPENSE_CATEGORY, series::EXPENSE_MONTH)
    };
    let keys: HashSet<&Option<Uuid>> = rows.keys().chain(actual.keys()).collect();
    let (mut forecast_total, mut actual_total) = (0, 0);
    let mut observations = Vec::new();

    for row in keys {
        let forecast = rows.get(row).and_then(|months| months.get(month)).copied().unwrap_or(0);
        let real = actual
            .get(row)
            .and_then(|months| months.get(month))
            .copied()
            .unwrap_or(0)
            .max(0);
        forecast_total += forecast;
        actual_total += real;

        if forecast != 0 || real != 0 {
            observations.push(Observation {
                series: names.0,
                horizon,
                forecast,
                actual: real,
                band: Some(band_of_estimate(kind, forecast)),
                floor,
            });
        }
    }

    if forecast_total != 0 || actual_total != 0 {
        observations.push(Observation {
            series: names.1,
            horizon,
            forecast: forecast_total,
            actual: actual_total,
            band: Some(band_of_estimate(kind, forecast_total)),
            floor,
        });
    }

    observations
}

/// What each measured account really moved, by side, parent category (none for "Other") and month,
/// over the money the estimates learn from.
async fn actual_flows(
    user: &User,
    space_id: Uuid,
    accounts: &[Account],
    from: Date,
    to: Date,
) -> laravel::Result<Flows> {
    let parents = history::parent_categories(user.id).await?;
    let transactions = history::estimable_transactions(user.id, space_id, from, to).await?;
    let legs = pair(&transactions);
    let included: HashMap<Uuid, &Account> = accounts.iter().map(|account| (account.id, account)).collect();
    let mut flows = Flows::default();

    for transaction in &transactions {
        let Some(kind) = side_of(transaction) else { continue };
        let Some(account) = included.get(&transaction.account_id) else {
            continue;
        };
        if legs.get(&transaction.id).is_some_and(|leg| leg.is_internal()) {
            continue;
        }

        let parent = transaction.category_id.and_then(|id| parents.get(&id)).copied();
        let share = account.share_of_amount(transaction.amount);
        flows.add(
            transaction.account_id,
            kind,
            parent,
            month_key(transaction.transaction_date),
            if kind == ForecastEstimateKind::Income {
                share
            } else {
                -share
            },
        );
    }

    Ok(flows)
}
