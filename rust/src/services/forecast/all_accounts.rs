//! `App\Services\Forecast\ForecastAllAccountsPresenter`: several accounts together, as "All
//! accounts" and "Available money" show them. The total is projected in the user's currency (an
//! account whose currency has no rate today is left out and named), with the account in the worst
//! trouble and whether the others can cover it, the plan of every account with each group's totals,
//! and each account's own projection next to it.

use std::collections::{BTreeSet, HashMap, HashSet};

use laravel::str::Uuid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::enums::{ForecastAlertLevel, ForecastEstimateKind};
use crate::models::Account;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::forecast::alerts;
use crate::services::forecast::calendar::horizon_end;
use crate::services::forecast::context::{AccountSummary, ForecastContext};
use crate::services::forecast::past::{self, PastMonth};
use crate::services::forecast::presenter::{PAST_MONTHS, end_and_lowest, extend};
use crate::services::forecast::projector::{ProjectedMonth, ProjectionAccount, ProjectionInput, project};
use crate::services::forecast::rows::{self, GroupCurrent, GroupEstimates, GroupRow, LineRow, MonthMap};

const LEVEL_SPLIT: &str = "split";
const LEVEL_SHORT: &str = "short";
const LEVEL_OK: &str = "ok";

/// An account next to the total, with its own projection.
#[derive(Serialize)]
struct AccountForecast<'a> {
    #[serde(flatten)]
    summary: AccountSummary,
    projection: &'a [ProjectedMonth],
}

/// Amounts converted into the user's currency at today's rate.
struct Converter<'a> {
    context: &'a ForecastContext,
    rates: ExchangeRates,
}

impl Converter<'_> {
    async fn convert(&mut self, currency: &str, amount: i64) -> laravel::Result<i64> {
        self.rates
            .convert(currency, &self.context.user_currency, amount, self.context.today)
            .await
    }
}

/// The view of the context's accounts together.
///
/// # Errors
///
/// Fails when the rates, the history or the plan's rows can't be read.
pub async fn present(context: &ForecastContext) -> laravel::Result<Value> {
    let mut converter = Converter {
        context,
        rates: ExchangeRates::default(),
    };
    let unconverted = unconverted(context, &mut converter.rates).await?;
    let currencies: Vec<(Uuid, String)> = context
        .included
        .iter()
        .filter(|account| !unconverted.contains(&account.currency_code))
        .map(|account| (account.id, account.currency_code.clone()))
        .collect();
    let currencies: HashMap<Uuid, String> = currencies.into_iter().collect();
    let converted = converted(&context.plan.input, &currencies, &mut converter).await?;
    let mut total = project(&converted).total;
    total.truncate(context.visible_count);
    let months: Vec<String> = total.iter().map(|month| month.month.clone()).collect();
    let until = horizon_end(
        context.today,
        i32::try_from(context.visible_count).expect("a few months"),
    );

    let mut kpis = json!({
        "balanceToday": converted.accounts.iter().map(|account| account.opening_balance).sum::<i64>(),
        "accountCount": converted.accounts.len(),
        "saved": total.iter().map(|month| month.income).sum::<i64>() - total.iter().map(|month| month.expenses).sum::<i64>(),
        "growth": total.iter().map(|month| month.growth).sum::<i64>(),
        "moved": moved(&converted, context, until),
    });
    let end = end_and_lowest(&total);
    extend(&mut kpis, json!({ "end": end["end"] }));

    let mut plan = serde_json::to_value(plan(context, &currencies, &months, &mut converter).await?)?;
    extend(
        &mut plan,
        json!({
            "growth": MonthMap(total.iter().map(|month| (month.month.clone(), month.growth)).collect()),
            "transferEffect": MonthMap(total.iter().map(|month| (month.month.clone(), month.transfers)).collect()),
        }),
    );

    Ok(json!({
        "projection": total,
        "unconvertedCurrencies": unconverted,
        "past": past_months(context, &currencies, &mut converter).await?,
        "accountForecasts": context.included.iter().map(|account| AccountForecast {
            summary: context.account_summary(account),
            projection: context.visible_months(account.id),
        }).collect::<Vec<_>>(),
        "alert": alert(context, &currencies, &mut converter).await?,
        "lockedAlertCount": (!context.is_pro).then(|| locked_alert_count(context)),
        "kpis": kpis,
        "plan": plan,
    }))
}

/// The currencies of the accounts without a rate into the user's today, in the order first seen.
async fn unconverted(context: &ForecastContext, rates: &mut ExchangeRates) -> laravel::Result<Vec<String>> {
    let mut seen = Vec::new();
    for account in &context.included {
        if !seen.contains(&account.currency_code) {
            seen.push(account.currency_code.clone());
        }
    }

    let mut unconverted = Vec::new();
    for currency in seen {
        if rates
            .convert_or_null(&currency, &context.user_currency, 1, context.today)
            .await?
            .is_none()
        {
            unconverted.push(currency);
        }
    }

    Ok(unconverted)
}

/// The projection input of the accounts counted, every amount in the user's currency. A transfer is
/// converted at its source's rate on both sides, so it stays neutral in the total.
async fn converted(
    input: &ProjectionInput,
    currencies: &HashMap<Uuid, String>,
    converter: &mut Converter<'_>,
) -> laravel::Result<ProjectionInput> {
    let currency_of = |id: Option<&str>| {
        id.and_then(|id| id.parse().ok())
            .and_then(|id: Uuid| currencies.get(&id))
    };
    let counted = |id: Option<&str>| currency_of(id).is_some();
    let user_currency = converter.context.user_currency.clone();

    let mut accounts = Vec::new();
    for account in input.accounts.iter().filter(|account| counted(Some(&account.id))) {
        let currency = currency_of(Some(&account.id))
            .cloned()
            .unwrap_or_else(|| user_currency.clone());
        accounts.push(ProjectionAccount {
            id: account.id.clone(),
            opening_balance: converter.convert(&currency, account.opening_balance).await?,
            annual_rate_bps: account.annual_rate_bps,
            minimum_balance: convert_optional(converter, &currency, account.minimum_balance).await?,
            trend_slope: convert_optional(converter, &currency, account.trend_slope).await?,
            trend_band: convert_optional(converter, &currency, account.trend_band).await?,
        });
    }

    let mut occurrences = Vec::new();
    for occurrence in input.occurrences.iter().filter(|occurrence| {
        counted(Some(&occurrence.account_id)) || counted(occurrence.destination_account_id.as_deref())
    }) {
        let currency = currency_of(Some(&occurrence.account_id))
            .or_else(|| currency_of(occurrence.destination_account_id.as_deref()))
            .cloned()
            .unwrap_or_else(|| user_currency.clone());
        let mut occurrence = occurrence.clone();
        occurrence.amount = converter.convert(&currency, occurrence.amount).await?;
        occurrences.push(occurrence);
    }

    let mut estimates = Vec::new();
    for estimate in input
        .estimates
        .iter()
        .filter(|estimate| counted(Some(&estimate.account_id)))
    {
        let currency = currency_of(Some(&estimate.account_id))
            .cloned()
            .unwrap_or_else(|| user_currency.clone());
        let mut estimate = estimate.clone();
        estimate.amount = converter.convert(&currency, estimate.amount).await?;
        estimates.push(estimate);
    }

    Ok(ProjectionInput {
        accounts,
        occurrences,
        estimates,
        start_date: input.start_date,
        horizon_months: input.horizon_months,
    })
}

async fn convert_optional(
    converter: &mut Converter<'_>,
    currency: &str,
    amount: Option<i64>,
) -> laravel::Result<Option<i64>> {
    match amount {
        Some(amount) => Ok(Some(converter.convert(currency, amount).await?)),
        None => Ok(None),
    }
}

/// The real months before today's, every account counted added up in the user's currency. A
/// month's close is `None` unless every account's history reaches it; a total's lowest point is not
/// the sum of the accounts' lowest points, so it is left out.
async fn past_months(
    context: &ForecastContext,
    currencies: &HashMap<Uuid, String>,
    converter: &mut Converter<'_>,
) -> laravel::Result<Vec<PastMonth>> {
    let counted: Vec<&Account> = context
        .included
        .iter()
        .filter(|account| currencies.contains_key(&account.id))
        .collect();
    let mut by_account =
        past::for_accounts(context.user_id, context.space_id, &counted, context.today, PAST_MONTHS).await?;
    let mut months: Vec<PastMonth> = Vec::new();

    for account in counted {
        let currency = &currencies[&account.id];
        for month in by_account.remove(&account.id).unwrap_or_default() {
            let income = converter.convert(currency, month.income).await?;
            let expenses = converter.convert(currency, month.expenses).await?;
            let close = match month.close {
                Some(close) => Some(converter.convert(currency, close).await?),
                None => None,
            };
            let index = months
                .iter()
                .position(|seen| seen.month == month.month)
                .unwrap_or_else(|| {
                    months.push(PastMonth {
                        month: month.month.clone(),
                        income: 0,
                        expenses: 0,
                        close: Some(0),
                        min: None,
                    });
                    months.len() - 1
                });
            let sum = &mut months[index];
            sum.income += income;
            sum.expenses += expenses;
            sum.close = sum.close.zip(close).map(|(sum, close)| sum + close);
        }
    }

    Ok(months)
}

/// The account in the worst trouble, and whether the others can cover it.
async fn alert(
    context: &ForecastContext,
    currencies: &HashMap<Uuid, String>,
    converter: &mut Converter<'_>,
) -> laravel::Result<Value> {
    let mut strong: Option<(&Account, i64)> = None;
    for account in &context.included {
        let alert = &context.alerts[&account.id];
        if alert.level != Some(ForecastAlertLevel::Strong) {
            continue;
        }
        let min = converter
            .convert(&account.currency_code, alert.min.unwrap_or(0))
            .await?;
        if strong.is_none_or(|(_, lowest)| min < lowest) {
            strong = Some((account, min));
        }
    }

    let Some((strong, _)) = strong else {
        let soft_months: BTreeSet<&String> = context.alerts.values().flat_map(|alert| &alert.soft_months).collect();

        return Ok(json!({
            "level": if soft_months.is_empty() { LEVEL_OK } else { "soft" },
            "accountId": null,
            "month": null,
            "min": null,
            "minDate": null,
            "softMonths": soft_months,
            "transfer": null,
        }));
    };

    let alert = &context.alerts[&strong.id];
    let covered = others_cover(context, currencies, converter).await?;

    Ok(json!({
        "level": if covered { LEVEL_SPLIT } else { LEVEL_SHORT },
        "accountId": strong.id,
        "month": alert.month,
        "min": alert.min,
        "minDate": alert.min_date,
        "softMonths": [],
        "transfer": if covered { context.transfer_suggestion(strong, context.visible_months(strong.id)) } else { None },
    }))
}

/// Whether, in every month shown, what the liquid accounts have above their threshold covers what
/// the others are missing below theirs.
async fn others_cover(
    context: &ForecastContext,
    currencies: &HashMap<Uuid, String>,
    converter: &mut Converter<'_>,
) -> laravel::Result<bool> {
    for index in 0..context.visible_count {
        let mut room = 0;
        for account in &context.included {
            let Some(threshold) = context.threshold(account.id) else {
                continue;
            };
            if !currencies.contains_key(&account.id) {
                continue;
            }
            let min = context
                .visible_months(account.id)
                .get(index)
                .map_or(0, |month| month.min);
            room += converter.convert(&account.currency_code, min - threshold).await?;
        }
        if room < 0 {
            return Ok(false);
        }
    }

    Ok(true)
}

/// How many of the months the free plan hides hold a problem on any account.
fn locked_alert_count(context: &ForecastContext) -> usize {
    let mut months = HashSet::new();
    for account in &context.included {
        for month in context.locked_months(account.id) {
            if alerts::level_of(month, context.threshold(account.id)) == Some(ForecastAlertLevel::Strong) {
                months.insert(month.month.as_str());
            }
        }
    }

    months.len()
}

/// What the transfers between two of the view's accounts move up to `until`, in the user's
/// currency: money that changes place, not the total.
fn moved(converted: &ProjectionInput, context: &ForecastContext, until: laravel::time::civil::Date) -> i64 {
    let included: HashSet<String> = context.included.iter().map(|account| account.id.to_string()).collect();

    converted
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.date <= until
                && included.contains(&occurrence.account_id)
                && occurrence
                    .destination_account_id
                    .as_ref()
                    .is_some_and(|id| included.contains(id))
        })
        .map(|occurrence| occurrence.amount.abs())
        .sum()
}

#[derive(Serialize)]
struct AllAccountsPlan {
    income: Vec<GroupRow>,
    expenses: Vec<GroupRow>,
    transfers: Vec<LineRow>,
}

/// The plan of every account, each group with only the view's accounts and what it adds up to in
/// the user's currency.
async fn plan(
    context: &ForecastContext,
    currencies: &HashMap<Uuid, String>,
    months: &[String],
    converter: &mut Converter<'_>,
) -> laravel::Result<AllAccountsPlan> {
    let rows = rows::build_all(context.user_id, &context.plan, months).await?;
    let included: HashSet<Uuid> = context.included.iter().map(|account| account.id).collect();

    let mut sections = Vec::new();
    for groups in [rows.income, rows.expenses] {
        let mut shown = Vec::new();
        for mut group in groups {
            group.items.retain(|row| included.contains(&row.account_id));
            if let GroupEstimates::PerAccount { estimates } = &mut group.estimates {
                estimates.retain(|row| row.account_id.is_some_and(|id| included.contains(&id)));
            }
            let has_estimates =
                matches!(&group.estimates, GroupEstimates::PerAccount { estimates } if !estimates.is_empty());
            if group.items.is_empty() && !has_estimates {
                continue;
            }
            with_totals(&mut group, currencies, converter).await?;
            shown.push(group);
        }
        sections.push(shown);
    }
    let expenses = sections.pop().unwrap_or_default();
    let income = sections.pop().unwrap_or_default();

    Ok(AllAccountsPlan {
        income,
        expenses,
        transfers: rows
            .transfers
            .into_iter()
            .filter(|row| {
                included.contains(&row.account_id)
                    || row
                        .definition
                        .destination_account_id
                        .as_ref()
                        .and_then(|id| id.parse().ok())
                        .is_some_and(|id: Uuid| included.contains(&id))
            })
            .collect(),
    })
}

/// A group's totals by month in the user's currency, and what this month really moved of it.
async fn with_totals(
    group: &mut GroupRow,
    currencies: &HashMap<Uuid, String>,
    converter: &mut Converter<'_>,
) -> laravel::Result<()> {
    let mut totals = MonthMap::default();
    let mut real = 0;
    let mut pending = false;

    for line in &group.items {
        if let Some(currency) = currencies.get(&line.account_id) {
            for (month, amount) in &line.amounts.0 {
                *totals.0.entry(month.clone()).or_insert(0) += converter.convert(currency, *amount).await?;
            }
            real += converter.convert(currency, line.current.real.unwrap_or(0)).await?;
        }
        pending = pending || line.current.status == "pending";
    }

    if let GroupEstimates::PerAccount { estimates } = &group.estimates {
        for estimate in estimates {
            let Some(currency) = estimate.account_id.and_then(|id| currencies.get(&id)) else {
                continue;
            };
            for (month, amount) in &estimate.amounts.0 {
                *totals.0.entry(month.clone()).or_insert(0) += converter.convert(currency, *amount).await?;
            }
            let sign = if estimate.kind == ForecastEstimateKind::Income {
                1
            } else {
                -1
            };
            let spent = estimate.current.map_or(0, |current| current.spent);
            real += sign * converter.convert(currency, spent).await?;
        }
    }

    group.totals = Some(totals);
    group.current = Some(GroupCurrent { real, pending });

    Ok(())
}
