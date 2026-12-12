//! `App\Services\Forecast\ForecastDrift` and `Data\DriftSuggestion`: the update a line's last
//! payments suggest ("your rent is now 950: update it?").

use std::collections::HashMap;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::models::concerns::SoftDeletes;
use crate::models::{ForecastItem, ForecastMatch, Transaction, User};
use crate::services::forecast::calendar::{horizon_end, next_day};
use crate::services::forecast::occurrences::{self, ExpandableItem};

/// Payments in a row that must be beyond the tolerance, the same way, for a line to drift.
const CONSECUTIVE_PAYMENTS: usize = 2;

/// What a line's amount would become, from when its payments moved to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftSuggestion {
    pub item_id: Uuid,
    pub amount: i64,
    pub since: Date,
    #[serde(skip)]
    pub last_paid_on: Option<Date>,
}

/// The suggestion of each line that has one, by line id (`suggestions()`).
///
/// # Errors
///
/// Fails when the matches can't be read.
pub async fn suggestions(items: &[ForecastItem]) -> laravel::Result<HashMap<Uuid, DriftSuggestion>> {
    let mut items = items.to_vec();
    items.load(ForecastItem::versions).await?;
    let matches = ForecastMatch::query()
        .filter(
            ForecastMatch::forecast_item_id.is_in(items.iter().map(|item| item.id).collect::<Vec<_>>())
                & ForecastMatch::transaction.exists_where(Transaction::not_deleted()),
        )
        .with(ForecastMatch::transaction)
        .order_by(ForecastMatch::occurrence_date.desc())
        .get()
        .await?;
    let mut by_item: HashMap<Uuid, Vec<ForecastMatch>> = HashMap::new();
    for found in matches {
        by_item.entry(found.forecast_item_id).or_default().push(found);
    }

    Ok(items
        .iter()
        .filter_map(|item| {
            let own = by_item.get(&item.id).map_or(&[][..], Vec::as_slice);

            evaluate(item, own).map(|suggestion| (item.id, suggestion))
        })
        .collect())
}

/// The suggestion for one line, if it has one (`suggestionFor()`).
///
/// # Errors
///
/// Fails when the matches can't be read.
pub async fn suggestion_for(item: &ForecastItem) -> laravel::Result<Option<DriftSuggestion>> {
    Ok(suggestions(std::slice::from_ref(item)).await?.remove(&item.id))
}

/// The scheduled date the new amount starts on: the first occurrence after the last payment, and
/// not before today (`startsOn()`).
///
/// # Errors
///
/// Fails when the line can't be read.
pub async fn starts_on(user: &User, item: &ForecastItem, suggestion: &DriftSuggestion) -> laravel::Result<Date> {
    let today = user.local_today();
    let from = suggestion.last_paid_on.map_or(today, |paid| today.max(next_day(paid)));
    let occurrences = occurrences::expand([&ExpandableItem::load(item.id).await?], from, horizon_end(from, 13));

    Ok(occurrences.first().map_or(from, |next| next.occurrence_date))
}

fn evaluate(item: &ForecastItem, matches: &[ForecastMatch]) -> Option<DriftSuggestion> {
    let current_from = item.versions.iter().map(|version| version.effective_from).max();
    let latest: Vec<&ForecastMatch> = matches
        .iter()
        .filter(|found| {
            found
                .transaction
                .try_loaded()
                .is_some_and(|transaction| transaction.account_id == item.account_id)
                && current_from.is_none_or(|from| found.occurrence_date >= from)
        })
        .take(CONSECUTIVE_PAYMENTS)
        .collect();
    if latest.len() < CONSECUTIVE_PAYMENTS || !drifts_together(item, &latest) {
        return None;
    }
    let (first, last) = (latest.first()?, latest.last()?);

    Some(DriftSuggestion {
        item_id: item.id,
        amount: first.transaction.try_loaded()?.amount,
        since: last.occurrence_date,
        last_paid_on: Some(first.occurrence_date),
    })
}

/// Every payment beyond the line's tolerance, all on the same side.
fn drifts_together(item: &ForecastItem, matches: &[&ForecastMatch]) -> bool {
    let beyond = matches
        .iter()
        .all(|found| found.deviation.abs() > item.amount_tolerance);
    let mut signs: Vec<i64> = matches.iter().map(|found| found.deviation.signum()).collect();
    signs.sort_unstable();
    signs.dedup();

    beyond && signs.len() == 1
}
