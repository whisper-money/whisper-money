//! What the forecast still expects for the rest of the month in progress, for the cash-flow page
//! (`ForecastRestOfMonth`).

use std::collections::HashSet;

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::{ForecastItem, ForecastMatch, User};
use crate::services::forecast::calendar::{horizon_end, month_key, month_start};
use crate::services::forecast::estimates::CategoryEstimate;
use crate::services::forecast::occurrences::Occurrence;
use crate::services::forecast::plan::{self, ForecastPlan};
use crate::services::forecast::projector::{ProjectionInput, project};
use crate::services::forecast::{enum_value, history};

/// The month's pending lines, what is left of each category's estimate and the balance it ends
/// on, over the user's day-to-day accounts in their currency; `None` without a forecast line or
/// such an account.
///
/// # Errors
///
/// Fails when the lines, the accounts or the plan can't be read.
pub async fn for_user(user: &User, space_id: Uuid) -> laravel::Result<Option<Value>> {
    if !ForecastItem::any_live(user.id, space_id).await? {
        return Ok(None);
    }

    let settings = plan::settings(user.id, space_id).await?;
    let account_ids: Vec<Uuid> = plan::included(user.id, space_id, &settings)
        .await?
        .into_iter()
        .filter(|account| {
            account.r#type.has_transaction_ledger()
                && account.r#type.has_balance()
                && account.currency_code.eq_ignore_ascii_case(&user.currency_code)
        })
        .map(|account| account.id)
        .collect();
    if account_ids.is_empty() {
        return Ok(None);
    }

    let today = user.local_today();
    let forecast = plan::build(user, space_id, Some(&account_ids), 1, today).await?;
    let pending = pending(&forecast, today).await?;
    let selected: HashSet<String> = account_ids.iter().map(ToString::to_string).collect();

    Ok(Some(json!({
        "month": month_key(today),
        "currencyCode": user.currency_code,
        "lines": lines(&forecast, &pending, &selected),
        "estimates": left_of_estimates(user.id, &forecast.category_estimates).await?,
        "endBalance": end_balance(&forecast, pending),
    })))
}

/// The month's occurrences no transaction paid yet. An override can move an occurrence into this
/// month from the one before or after it, so the matches of those count too.
async fn pending(plan: &ForecastPlan, today: Date) -> laravel::Result<Vec<Occurrence>> {
    let first = today.first_of_month();
    let paid: HashSet<(String, Date)> = ForecastMatch::query()
        .filter(
            ForecastMatch::forecast_item_id.is_in(plan.items.iter().map(|line| line.item.id).collect::<Vec<_>>())
                & ForecastMatch::occurrence_date.between(month_start(first, -1), horizon_end(first, 2)),
        )
        .get()
        .await?
        .into_iter()
        .map(|paid| (paid.forecast_item_id.to_string(), paid.occurrence_date))
        .collect();

    Ok(plan
        .input
        .occurrences
        .iter()
        .filter(|occurrence| !paid.contains(&(occurrence.item_id.clone(), occurrence.occurrence_date)))
        .cloned()
        .collect())
}

/// What an occurrence does to the accounts shown: a transfer between two of them, nothing.
fn effect_on(occurrence: &Occurrence, selected: &HashSet<String>) -> i64 {
    let out = if selected.contains(&occurrence.account_id) {
        occurrence.amount
    } else {
        0
    };
    let incoming = match &occurrence.destination_account_id {
        Some(destination) if selected.contains(destination) => occurrence.amount,
        _ => 0,
    };

    out - incoming
}

/// Each pending occurrence by what it does to the accounts shown, soonest first.
fn lines(plan: &ForecastPlan, pending: &[Occurrence], selected: &HashSet<String>) -> Vec<Value> {
    let names = plan.occurrence_names();

    pending
        .iter()
        .filter_map(|occurrence| {
            let amount = effect_on(occurrence, selected);
            (amount != 0).then(|| {
                json!({
                    "name": names.get(&occurrence.item_id).cloned().unwrap_or_default(),
                    "date": occurrence.date,
                    "amount": amount,
                })
            })
        })
        .collect()
}

/// What is left of each parent category's estimate, signed, largest first; a `None` name is
/// "Other income" or "Other spending", as `kind` says.
async fn left_of_estimates(user_id: Uuid, estimates: &[CategoryEstimate]) -> laravel::Result<Vec<Value>> {
    let mut rows: Vec<(String, Option<Uuid>, i64)> = Vec::new();
    for estimate in estimates {
        let kind = enum_value(&estimate.kind);
        match rows
            .iter_mut()
            .find(|(seen, category, _)| *seen == kind && *category == estimate.category_id)
        {
            Some((_, _, amount)) => *amount += estimate.signed_amount(),
            None => rows.push((kind, estimate.category_id, estimate.signed_amount())),
        }
    }
    rows.retain(|(_, _, amount)| *amount != 0);
    rows.sort_by_key(|(_, _, amount)| -amount.abs());

    let names = history::category_names(
        rows.iter().filter_map(|(_, category, _)| *category).collect(),
        Some(user_id),
    )
    .await?;

    Ok(rows
        .into_iter()
        .map(|(kind, category, amount)| {
            json!({
                "name": category.and_then(|id| names.get(&id)),
                "kind": kind,
                "amount": amount,
            })
        })
        .collect())
}

/// Where the accounts shown close the month with only the pending occurrences still to come.
fn end_balance(plan: &ForecastPlan, pending: Vec<Occurrence>) -> i64 {
    let input = ProjectionInput {
        occurrences: pending,
        ..plan.input.clone()
    };

    project(&input)
        .accounts
        .iter()
        .map(|account| account.months.first().map_or(0, |month| month.close))
        .sum()
}
