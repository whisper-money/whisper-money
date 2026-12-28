//! The charges the user keeps paying (`RecurringDetector`, `RecurringCharges`,
//! `RecurringChargesPresenter`, `RecurringChargeHistory`, `Data/RecurringCharge`): what the
//! Transactions page's "Recurring charges" panel shows.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::enums::{ForecastConfidence, ForecastFrequency, ForecastSuggestionKind, RecurringChargeKind};
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, ForecastRecurringKind, ForecastRecurringView, Transaction, User};
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::suggestions::{ForecastCandidate, annual, build, days_between, groups, has_stopped};
use crate::services::forecast::transfers::{self, TransferLeg};
use crate::services::forecast::{enum_value, history, median_of, plan};
use crate::support::cache_store::SerializedValues;
use crate::support::money::round_half_away;

/// How far back the history is read: far enough to always hold the last two charges of a yearly
/// payment that is still going.
const HISTORY_MONTHS: i32 = 25;
/// How long the charges worked out for a space are kept.
const KEPT_FOR: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// How many of the latest charges the amount is the median of.
const AMOUNT_CHARGES: usize = 3;
/// How many months a charge's history covers, the month in progress included.
const HISTORY_WINDOW_MONTHS: i32 = 12;

const MIN_CHARGES: usize = 3;
const MIN_HIGH_CONFIDENCE_CHARGES: usize = 4;
const FITTING_SHARE: f64 = 0.75;
const AMOUNT_BAND: f64 = 0.10;
/// How far the amounts of only three charges may move: their timing alone is thin evidence.
const THREE_CHARGES_AMOUNT_BAND: f64 = 0.50;
const DAY_BAND: i64 = 3;

/// Days between two charges that fit each period, by its months, shortest period first.
const GAP_DAYS: [(i32, i64, i64, ForecastFrequency); 5] = [
    (1, 26, 35, ForecastFrequency::Monthly),
    (2, 56, 66, ForecastFrequency::Bimonthly),
    (3, 84, 98, ForecastFrequency::Quarterly),
    (6, 175, 190, ForecastFrequency::Semiannual),
    (12, 350, 380, ForecastFrequency::Yearly),
];

/// A charge the user keeps paying (`Data\RecurringCharge`): `amount` what it takes each time, in
/// positive minor units of its account's currency, `monthly` and `yearly` what that comes to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurringCharge {
    pub key: String,
    pub name: String,
    pub account_id: Uuid,
    pub currency_code: String,
    /// The top-level category of the charges' most frequent one.
    pub category_id: Option<Uuid>,
    pub frequency: ForecastFrequency,
    pub amount: i64,
    pub monthly: i64,
    pub yearly: i64,
    pub last_charged_on: Date,
    pub next_charge_on: Date,
    /// The charges it was detected from, oldest first.
    pub transaction_ids: Vec<Uuid>,
}

impl RecurringCharge {
    /// What the panel names a charge by across visits: its account and identity, hashed.
    #[must_use]
    pub fn key_of(account_id: Uuid, identity: &str) -> String {
        hex::encode(Sha1::digest(format!("{account_id}|{identity}").as_bytes()))
    }
}

/// The charges the user pays in the space as they were worked out in the last three days, or now
/// (`RecurringCharges::for()`): everyday transactions and scheduled syncs don't bring them up to
/// date, [`forget`] does. None is kept too. PHP keeps them under the same key.
///
/// # Errors
///
/// Fails when the charges can't be worked out or kept.
pub async fn kept(user: &User, space_id: Uuid) -> laravel::Result<Vec<RecurringCharge>> {
    let cache = SerializedValues::database()?;
    let key = kept_key(user.id, space_id);
    if let Some(charges) = cache
        .list(&key)
        .await?
        .and_then(|charges| serde_json::from_value(charges.into()).ok())
    {
        return Ok(charges);
    }
    let charges = for_user(user.id, space_id, user.local_today()).await?;
    cache
        .put_array(&key, &serde_json::to_value(&charges)?, KEPT_FOR)
        .await?;

    Ok(charges)
}

/// Drops the kept charges of the space, so the next ask works them out again
/// (`RecurringCharges::forget()`).
///
/// # Errors
///
/// Fails when the cache can't be written.
pub async fn forget(user_id: Uuid, space_id: Uuid) -> laravel::Result<()> {
    SerializedValues::database()?
        .release(&kept_key(user_id, space_id))
        .await
}

/// "v2" as in PHP: bump both when the charge's fields or the detection change.
fn kept_key(user_id: Uuid, space_id: Uuid) -> String {
    format!("forecast:recurring-charges:v2:{user_id}:{space_id}")
}

/// The charges the user pays out of the forecast's accounts in the space, worked out afresh for a
/// day, the most a month costs first (`RecurringCharges::for()` with its own `$today`): what
/// repeats, and the yearly charges two payments prove.
///
/// # Errors
///
/// Fails when the accounts, the history or the categories can't be read.
pub async fn for_user(user_id: Uuid, space_id: Uuid, today: Date) -> laravel::Result<Vec<RecurringCharge>> {
    let settings = plan::settings(user_id, space_id).await?;
    let account_ids: Vec<Uuid> = plan::included(user_id, space_id, &settings)
        .await?
        .iter()
        .map(|account| account.id)
        .collect();
    let transactions = history::transactions(
        user_id,
        space_id,
        month_start(today, -HISTORY_MONTHS),
        today,
        Some(&account_ids),
    )
    .await?;
    let (groups, legs) = (groups(&transactions), transfers::pair(&transactions));
    let mut candidates = detect(&groups, &legs, today);
    candidates.extend(annual(&groups, &legs, today));
    let by_id: HashMap<Uuid, &Transaction> = transactions
        .iter()
        .map(|transaction| (transaction.id, transaction))
        .collect();
    let parents = history::parent_categories(user_id).await?;

    let mut charges: Vec<RecurringCharge> = candidates
        .iter()
        .filter(|candidate| candidate.amount < 0 && candidate.kind != ForecastSuggestionKind::Transfer)
        .map(|candidate| charge_of(candidate, &by_id, &parents))
        .collect();
    charges.sort_by(|a, b| b.monthly.cmp(&a.monthly).then_with(|| a.name.cmp(&b.name)));

    Ok(charges)
}

/// The charge with `key`, if the user still pays it in the space (`RecurringCharges::find()`).
///
/// # Errors
///
/// Fails when the charges can't be worked out.
pub async fn find(user: &User, space_id: Uuid, key: &str) -> laravel::Result<Option<RecurringCharge>> {
    Ok(kept(user, space_id).await?.into_iter().find(|charge| charge.key == key))
}

fn charge_of(
    candidate: &ForecastCandidate,
    by_id: &HashMap<Uuid, &Transaction>,
    parents: &HashMap<Uuid, Uuid>,
) -> RecurringCharge {
    let ids = &candidate.transaction_ids;
    let recent = &ids[ids.len().saturating_sub(AMOUNT_CHARGES)..];
    let amount = median_of(
        recent
            .iter()
            .map(|id| by_id.get(id).map_or(0, |charge| charge.amount.abs()))
            .collect(),
    );
    let yearly = amount * i64::from(candidate.frequency.per_year().unwrap_or(0));

    RecurringCharge {
        key: RecurringCharge::key_of(candidate.account_id, &candidate.identity()),
        name: candidate.name.clone(),
        account_id: candidate.account_id,
        currency_code: candidate.currency_code.clone(),
        category_id: candidate.category_id.and_then(|id| parents.get(&id).copied()),
        frequency: candidate.frequency,
        amount,
        monthly: monthly_of(yearly),
        yearly,
        last_charged_on: candidate.last_charged_on,
        next_charge_on: candidate.next_date,
        transaction_ids: candidate.transaction_ids.clone(),
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a yearly amount in minor units, divided as PHP does in floats"
)]
fn monthly_of(yearly: i64) -> i64 {
    round_half_away(yearly as f64 / 12.0) as i64
}

/// The lines the history repeats on a schedule (`RecurringDetector::detect()`): each fingerprint's
/// charges, then the charges without one clustered by amount and day of the month. The incoming
/// side of a transfer between the user's accounts is left out.
/// Public because the recurring detector tests call it with the history they built.
pub fn detect(
    groups: &[(String, Vec<&Transaction>)],
    legs: &HashMap<Uuid, TransferLeg>,
    today: Date,
) -> Vec<ForecastCandidate> {
    let without_fingerprint: Vec<&Transaction> = groups
        .iter()
        .filter(|(fingerprint, _)| fingerprint.is_empty())
        .flat_map(|(_, charges)| charges.iter().copied())
        .collect();
    let grouped = groups
        .iter()
        .filter(|(fingerprint, _)| !fingerprint.is_empty())
        .map(|(fingerprint, charges)| (Some(fingerprint.clone()), charges.clone()))
        .chain(
            amount_and_day_groups(&without_fingerprint)
                .into_iter()
                .map(|charges| (None, charges)),
        );

    grouped
        .filter_map(|(fingerprint, charges)| {
            let candidate = candidate_for(&charges, fingerprint, legs, today)?;
            (!is_incoming_transfer(&charges, legs)).then_some(candidate)
        })
        .collect()
}

/// An account and whether money goes out of it.
type Direction = (Uuid, bool);

/// Charges close in amount and day of the month, oldest first.
type Cluster<'a> = Vec<&'a Transaction>;

/// Each account and direction's charges clustered around the first of each cluster, by amount and
/// by day of the month, oldest first.
fn amount_and_day_groups<'a>(transactions: &[&'a Transaction]) -> Vec<Vec<&'a Transaction>> {
    let mut clusters: Vec<(Direction, Vec<Cluster>)> = Vec::new();
    for transaction in transactions {
        let key = (transaction.account_id, transaction.amount < 0);
        let index = match clusters.iter().position(|(seen, _)| *seen == key) {
            Some(index) => index,
            None => {
                clusters.push((key, Vec::new()));
                clusters.len() - 1
            }
        };
        let of_key = &mut clusters[index].1;
        match of_key.iter().position(|cluster| fits(cluster[0], transaction)) {
            Some(cluster) => of_key[cluster].push(transaction),
            None => of_key.push(vec![transaction]),
        }
    }

    clusters.into_iter().flat_map(|(_, clusters)| clusters).collect()
}

#[allow(
    clippy::cast_precision_loss,
    reason = "minor-unit amounts compared in floats, as PHP does"
)]
fn fits(reference: &Transaction, transaction: &Transaction) -> bool {
    let amount_gap = (transaction.amount.abs() - reference.amount.abs()).abs();
    let day_gap = i64::from((transaction.transaction_date.day() - reference.transaction_date.day()).abs());

    amount_gap as f64 <= reference.amount.abs() as f64 * AMOUNT_BAND && day_gap.min(31 - day_gap) <= DAY_BAND
}

fn candidate_for(
    charges: &[&Transaction],
    fingerprint: Option<String>,
    legs: &HashMap<Uuid, TransferLeg>,
    today: Date,
) -> Option<ForecastCandidate> {
    if charges.len() < MIN_CHARGES
        || (charges.len() == MIN_CHARGES && !amount_within(charges, THREE_CHARGES_AMOUNT_BAND))
    {
        return None;
    }
    let (months, frequency, every_gap_fits) = schedule(charges)?;
    if has_stopped(charges.last()?.transaction_date, months, today) {
        return None;
    }
    let confidence = if fingerprint.is_some()
        && every_gap_fits
        && charges.len() >= MIN_HIGH_CONFIDENCE_CHARGES
        && amount_within(charges, AMOUNT_BAND)
    {
        ForecastConfidence::High
    } else {
        ForecastConfidence::Review
    };

    Some(build(charges, frequency, confidence, fingerprint, legs))
}

/// The period most gaps between the charges fit, when enough of them do, and whether all do.
#[allow(clippy::cast_precision_loss, reason = "a count of gaps, as PHP compares it")]
fn schedule(charges: &[&Transaction]) -> Option<(i32, ForecastFrequency, bool)> {
    let gaps: Vec<i64> = charges
        .windows(2)
        .map(|pair| days_between(pair[0].transaction_date, pair[1].transaction_date))
        .collect();
    let mut best: Option<(i32, ForecastFrequency, usize)> = None;
    for (months, min, max, frequency) in GAP_DAYS {
        let fitting = gaps.iter().filter(|gap| (min..=max).contains(*gap)).count();
        if fitting > best.map_or(0, |(_, _, fits)| fits) {
            best = Some((months, frequency, fitting));
        }
    }
    let (months, frequency, fitting) = best?;
    if (fitting as f64) < gaps.len() as f64 * FITTING_SHARE {
        return None;
    }

    Some((months, frequency, fitting == gaps.len()))
}

/// Whether the amounts moved at most `band` of the largest one.
#[allow(
    clippy::cast_precision_loss,
    reason = "minor-unit amounts compared in floats, as PHP does"
)]
fn amount_within(charges: &[&Transaction], band: f64) -> bool {
    let amounts = charges.iter().map(|charge| charge.amount.abs());
    let (largest, smallest) = (amounts.clone().max().unwrap_or(0), amounts.min().unwrap_or(0));

    (largest - smallest) as f64 <= largest as f64 * band
}

/// Whether most charges are the incoming side of a transfer from another of the user's accounts.
fn is_incoming_transfer(charges: &[&Transaction], legs: &HashMap<Uuid, TransferLeg>) -> bool {
    let internal = charges
        .iter()
        .filter(|charge| legs.get(&charge.id).is_some_and(TransferLeg::is_internal))
        .count();

    charges[0].amount > 0 && internal * 2 > charges.len()
}

/// The panel's charges with what the user made of them, what they cost by currency, how many are
/// still to review, and apart, so they can be restored, the ones the user said are not recurring
/// (`RecurringChargesPresenter::present()`).
///
/// # Errors
///
/// Fails when the charges, the accounts or the user's kinds and views can't be read.
pub async fn present(user: &User, space_id: Uuid) -> laravel::Result<Value> {
    let charges = kept(user, space_id).await?;
    let account_ids: Vec<Uuid> = charges
        .iter()
        .map(|charge| charge.account_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let account_names: HashMap<Uuid, String> = Account::query()
        .filter(Account::id.is_in(account_ids) & Account::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|account| (account.id, account.name))
        .collect();
    let kinds: HashMap<String, ForecastRecurringKind> = ForecastRecurringKind::query()
        .filter(ForecastRecurringKind::user_id.eq(user.id) & ForecastRecurringKind::for_space(space_id))
        .get()
        .await?
        .into_iter()
        .map(|kind| (kind.charge_key.clone(), kind))
        .collect();
    let (dismissed, charges): (Vec<RecurringCharge>, Vec<RecurringCharge>) = charges
        .into_iter()
        .filter(|charge| account_names.contains_key(&charge.account_id))
        .partition(|charge| {
            kinds.get(&charge.key).and_then(|kind| kind.kind) == Some(RecurringChargeKind::NotRecurring)
        });
    let seen = seen_keys(user.id, space_id, &charges).await?;

    let mut unreviewed = 0;
    let presented: Vec<Value> = charges
        .iter()
        .map(|charge| {
            let kind = kinds.get(&charge.key);
            let is_new = !seen.contains(&charge.key);
            let classified = kind.and_then(|kind| kind.kind);
            if classified.is_none() || is_new {
                unreviewed += 1;
            }
            json!({
                "key": charge.key,
                "name": charge.name,
                "accountId": charge.account_id,
                "accountName": account_names.get(&charge.account_id),
                "currencyCode": charge.currency_code,
                "frequency": charge.frequency,
                "amount": charge.amount,
                "monthly": charge.monthly,
                "yearly": charge.yearly,
                "lastChargedOn": charge.last_charged_on,
                "nextChargeOn": charge.next_charge_on,
                "transactionIds": charge.transaction_ids,
                "kind": classified,
                "kindSource": kind.map(|kind| enum_value(&kind.source)),
                "isNew": is_new,
            })
        })
        .collect();

    Ok(json!({
        "charges": presented,
        "totals": totals(&charges),
        "dismissed": dismissed.iter().map(|charge| json!({
            "key": charge.key,
            "name": charge.name,
            "accountName": account_names.get(&charge.account_id),
            "currencyCode": charge.currency_code,
            "frequency": charge.frequency,
            "amount": charge.amount,
        })).collect::<Vec<_>>(),
        "unreviewedCount": unreviewed,
    }))
}

/// The keys of `charges` the user has seen in the space.
async fn seen_keys(user_id: Uuid, space_id: Uuid, charges: &[RecurringCharge]) -> laravel::Result<HashSet<String>> {
    Ok(ForecastRecurringView::query()
        .filter(
            ForecastRecurringView::user_id.eq(user_id)
                & ForecastRecurringView::for_space(space_id)
                & ForecastRecurringView::charge_key
                    .is_in(charges.iter().map(|charge| charge.key.clone()).collect::<Vec<_>>()),
        )
        .get()
        .await?
        .into_iter()
        .map(|view| view.charge_key)
        .collect())
}

/// What the charges cost a month and a year, per currency, in the order they first show up.
fn totals(charges: &[RecurringCharge]) -> Vec<Value> {
    let mut totals: Vec<(&str, i64, i64)> = Vec::new();
    for charge in charges {
        match totals
            .iter_mut()
            .find(|(currency, _, _)| *currency == charge.currency_code)
        {
            Some((_, monthly, yearly)) => {
                *monthly += charge.monthly;
                *yearly += charge.yearly;
            }
            None => totals.push((&charge.currency_code, charge.monthly, charge.yearly)),
        }
    }

    totals
        .into_iter()
        .map(|(currency, monthly, yearly)| json!({ "currencyCode": currency, "monthly": monthly, "yearly": yearly }))
        .collect()
}

/// What one charge took each of the last 12 calendar months, the month in progress included, and
/// every transaction it was detected from, newest first: a yearly charge last paid a year ago still
/// shows its payments (`RecurringChargeHistory::of()`).
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn history_of(user: &User, charge: &RecurringCharge) -> laravel::Result<Value> {
    let today = user.local_today();
    let from = month_start(today, -(HISTORY_WINDOW_MONTHS - 1));
    let transactions = Transaction::query()
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::id.is_in(charge.transaction_ids.clone())
                & Transaction::not_deleted()
                & Transaction::transaction_date.le(today),
        )
        .with(Transaction::account)
        .with(Transaction::category)
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .get()
        .await?;

    let mut months: Vec<HistoryMonth> = (0..HISTORY_WINDOW_MONTHS)
        .map(|offset| HistoryMonth {
            month: month_key(month_start(from, offset)),
            amount: 0,
            count: 0,
        })
        .collect();
    for transaction in &transactions {
        let key = month_key(transaction.transaction_date);
        if let Some(month) = months.iter_mut().find(|month| month.month == key) {
            month.amount -= transaction.amount;
            month.count += 1;
        }
    }
    let total: i64 = months.iter().map(|month| month.amount).sum();
    let average = months
        .iter()
        .position(|month| month.count > 0)
        .map_or(0, |first| average_of(total, months.len() - first));

    Ok(json!({
        "months": months,
        "transactions": transactions.iter().map(|transaction| json!({
            "id": transaction.id,
            "date": transaction.transaction_date,
            "description": transaction.description,
            "accountName": transaction.account.try_loaded().filter(|account| account.deleted_at.is_none()).map(|account| &account.name),
            "categoryName": transaction.category.try_loaded().and_then(Option::as_ref).map(|category| &category.name),
            "amount": transaction.amount,
            "currencyCode": transaction.currency_code,
        })).collect::<Vec<_>>(),
        "lastCharge": transactions.first().map(|last| -last.amount),
        "total": total,
        "average": average,
    }))
}

/// What a charge took in one calendar month (`Y-m`), and how many times.
#[derive(serde::Serialize)]
struct HistoryMonth {
    month: String,
    amount: i64,
    count: i64,
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a sum of minor units over a few months, divided as PHP does in floats"
)]
fn average_of(total: i64, months: usize) -> i64 {
    round_half_away(total as f64 / months as f64) as i64
}
