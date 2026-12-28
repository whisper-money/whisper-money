//! The yearly lines the history suggests (`ForecastSuggestions`, `AnnualSuggester`,
//! `CandidateBuilder`, `DescriptionFingerprint`, `Data/ForecastCandidate`) and how many are new
//! (`ForecastSuggestionCount`).

use std::collections::{HashMap, HashSet};

use laravel::cache;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::{ForecastConfidence, ForecastFrequency, ForecastSuggestionKind, RecurringChargeKind};
use crate::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{ForecastDismissal, ForecastItem, ForecastRecurringKind, Transaction, User};
use crate::services::description_tokenizer;
use crate::services::forecast::calendar::{add_months, month_start};
use crate::services::forecast::recurring::RecurringCharge;
use crate::services::forecast::transfers::{self, TransferLeg};
use crate::services::forecast::{enum_value, history, median_of, plan};
use crate::support::money::{round_half_away, to_minor};

/// How far back the history is read.
const HISTORY_MONTHS: i32 = 18;

/// How long a count stays cached: the refresh runs weekly.
const COUNT_TTL_DAYS: i64 = 8;

const MIN_GAP_DAYS: i64 = 335;
const MAX_GAP_DAYS: i64 = 396;
const AMOUNT_BAND: f64 = 0.15;
const MIN_MAJOR_UNITS: f64 = 30.0;

const AMOUNT_CHARGES: usize = 3;
const TOLERANCE_CHARGES: usize = 6;
/// How late a charge can be before its line counts as stopped.
const OVERDUE_DAYS: i64 = 7;
/// The least tolerance a line gets, as a share of its amount.
const MIN_TOLERANCE_SHARE: f64 = 0.10;
/// Days further apart than this are read across the turn of the month.
const MONTH_TURN_SPREAD: i8 = 15;

/// A forecast line the history suggests, for the user to confirm: nothing is stored until they do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastCandidate {
    pub kind: ForecastSuggestionKind,
    pub account_id: Uuid,
    pub currency_code: String,
    pub name: String,
    pub fingerprint: Option<String>,
    pub category_id: Option<Uuid>,
    pub frequency: ForecastFrequency,
    pub amount: i64,
    pub amount_tolerance: i64,
    pub anchor_day: i8,
    pub next_date: Date,
    pub last_charged_on: Date,
    pub confidence: ForecastConfidence,
    /// The charges it was built from, oldest first.
    pub transaction_ids: Vec<Uuid>,
    pub destination_account_id: Option<Uuid>,
    pub destination_unknown: bool,
}

impl ForecastCandidate {
    /// What the suggestion is recognised by across runs: its fingerprint, or its account,
    /// direction and day of the month.
    #[must_use]
    pub fn identity(&self) -> String {
        self.fingerprint.clone().unwrap_or_else(|| {
            let direction = if self.amount < 0 { "out" } else { "in" };
            format!("~{}:{direction}:{}", self.account_id, self.anchor_day)
        })
    }

    /// What the review names the suggestion by: two can share an identity on different accounts.
    #[must_use]
    pub fn review_key(&self) -> String {
        format!("{}|{}|{}", enum_value(&self.kind), self.account_id, self.identity())
    }
}

/// The yearly suggestions the user has neither dismissed nor planned (`ForecastSuggestions::for()`).
///
/// # Errors
///
/// Fails when the accounts, the history or the known lines can't be read.
pub async fn for_user(user_id: Uuid, space_id: Uuid, today: Date) -> laravel::Result<Vec<ForecastCandidate>> {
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
    let legs = transfers::pair(&transactions);
    let groups = groups(&transactions);
    let (dismissed, planned) = known_keys(user_id, space_id).await?;
    let not_recurring = not_recurring_keys(user_id, space_id).await?;

    Ok(annual(&groups, &legs, today)
        .into_iter()
        .filter(|candidate| {
            !dismissed.contains(&format!("{}|{}", enum_value(&candidate.kind), candidate.identity()))
                && !planned.contains(&format!("{}|{}", candidate.account_id, candidate.identity()))
                && !not_recurring.contains(&RecurringCharge::key_of(candidate.account_id, &candidate.identity()))
        })
        .collect())
}

/// How many new yearly suggestions there are, cached for a week and a day
/// (`ForecastSuggestionCount::for()`).
///
/// # Errors
///
/// Fails when the suggestions can't be read or the count can't be cached.
pub async fn count(user: &User, space_id: Uuid) -> laravel::Result<usize> {
    let key = count_key(user.id, space_id);
    // A count PHP cached is `serialize()`d, which reads here as a miss.
    if let Some(count) = cache::get::<usize>(&key).await.ok().flatten() {
        return Ok(count);
    }
    refresh(user, space_id).await
}

/// Works the count out again and caches it (`ForecastSuggestionCount::refresh()`).
///
/// # Errors
///
/// Fails when the suggestions can't be read or the count can't be cached.
pub async fn refresh(user: &User, space_id: Uuid) -> laravel::Result<usize> {
    let count = for_user(user.id, space_id, user.local_today()).await?.len();
    cache::put(&count_key(user.id, space_id), count, COUNT_TTL_DAYS.days()).await?;

    Ok(count)
}

/// Forgets the cached count, so the next read counts again (`ForecastSuggestionCount::forget()`).
///
/// # Errors
///
/// Fails when the cache can't be written.
pub async fn forget_count(user_id: Uuid, space_id: Uuid) -> laravel::Result<()> {
    cache::forget(&count_key(user_id, space_id)).await?;

    Ok(())
}

/// "yearly": counts cached before the review dropped its recurring step counted those too.
fn count_key(user_id: Uuid, space_id: Uuid) -> String {
    format!("forecast:new-yearly-suggestions:{user_id}:{space_id}")
}

/// Dismissals as `kind|fingerprint` and planned lines as `account|fingerprint`.
async fn known_keys(user_id: Uuid, space_id: Uuid) -> laravel::Result<(HashSet<String>, HashSet<String>)> {
    let dismissed = ForecastDismissal::query()
        .filter(ForecastDismissal::user_id.eq(user_id) & ForecastDismissal::for_space(space_id))
        .get()
        .await?
        .into_iter()
        .map(|dismissal| format!("{}|{}", enum_value(&dismissal.kind), dismissal.fingerprint))
        .collect();
    let planned = ForecastItem::query()
        .filter(
            ForecastItem::user_id.eq(user_id)
                & ForecastItem::for_space(space_id)
                & ForecastItem::not_deleted()
                & ForecastItem::not_archived()
                & ForecastItem::fingerprint.is_not_null(),
        )
        .get()
        .await?
        .into_iter()
        .filter_map(|item| Some(format!("{}|{}", item.account_id, item.fingerprint?)))
        .collect();

    Ok((dismissed, planned))
}

/// The keys of the charges the user said are not recurring.
async fn not_recurring_keys(user_id: Uuid, space_id: Uuid) -> laravel::Result<HashSet<String>> {
    Ok(ForecastRecurringKind::query()
        .filter(
            ForecastRecurringKind::user_id.eq(user_id)
                & ForecastRecurringKind::for_space(space_id)
                & ForecastRecurringKind::kind.eq(Some(RecurringChargeKind::NotRecurring)),
        )
        .pluck(ForecastRecurringKind::charge_key)
        .await?
        .into_iter()
        .collect())
}

/// The words that name a charge's counterparty: its creditor's, else its description's
/// (`DescriptionFingerprint::of()`).
#[must_use]
pub fn fingerprint(description: Option<&str>, creditor_name: Option<&str>) -> String {
    let from_creditor = normalized(creditor_name.unwrap_or_default());
    if from_creditor.is_empty() {
        normalized(description.unwrap_or_default())
    } else {
        from_creditor
    }
}

fn normalized(value: &str) -> String {
    description_tokenizer::stable_tokens(value).join(" ")
}

/// The history by account, direction and fingerprint, in the order given; zero amounts move nothing
/// and are left out (`DescriptionFingerprint::groups()`).
/// Public because the recurring detector tests call it with the history they built.
pub fn groups(transactions: &[Transaction]) -> Vec<(String, Vec<&Transaction>)> {
    let mut groups: Vec<(String, Vec<&Transaction>)> = Vec::new();
    let mut index: HashMap<(Uuid, bool, String), usize> = HashMap::new();
    for transaction in transactions.iter().filter(|transaction| transaction.amount != 0) {
        let fingerprint = fingerprint(Some(transaction.source_text()), transaction.creditor_name.as_deref());
        let key = (transaction.account_id, transaction.amount < 0, fingerprint.clone());
        let position = *index.entry(key).or_insert_with(|| {
            groups.push((fingerprint, Vec::new()));
            groups.len() - 1
        });
        groups[position].1.push(transaction);
    }

    groups
}

/// A line for every fingerprint charged exactly twice about a year apart, by about the same amount,
/// that hasn't stopped (`AnnualSuggester::suggest()`).
pub(crate) fn annual(
    groups: &[(String, Vec<&Transaction>)],
    legs: &HashMap<Uuid, TransferLeg>,
    today: Date,
) -> Vec<ForecastCandidate> {
    groups
        .iter()
        .filter(|(fingerprint, charges)| {
            !fingerprint.is_empty() && charges.len() == 2 && is_year_apart(charges[0], charges[1], today)
        })
        .map(|(fingerprint, charges)| {
            build(
                charges,
                ForecastFrequency::Yearly,
                ForecastConfidence::Review,
                Some(fingerprint.clone()),
                legs,
            )
        })
        .collect()
}

#[allow(
    clippy::cast_precision_loss,
    reason = "minor-unit amounts compared in floats, as PHP does"
)]
fn is_year_apart(earlier: &Transaction, later: &Transaction, today: Date) -> bool {
    let gap = days_between(earlier.transaction_date, later.transaction_date);
    let larger = earlier.amount.abs().max(later.amount.abs());
    let smaller = earlier.amount.abs().min(later.amount.abs());

    (MIN_GAP_DAYS..=MAX_GAP_DAYS).contains(&gap)
        && (larger - smaller) as f64 <= larger as f64 * AMOUNT_BAND
        && smaller >= to_minor(MIN_MAJOR_UNITS, &currency_of(later))
        && !has_stopped(later.transaction_date, 12, today)
}

/// Whether the charge after `last_charge` is more than a week overdue (`CandidateBuilder::hasStopped()`).
#[must_use]
pub fn has_stopped(last_charge: Date, step_months: i32, today: Date) -> bool {
    add_months(last_charge, step_months).saturating_add(OVERDUE_DAYS.days()) < today
}

fn currency_of(transaction: &Transaction) -> String {
    transaction.account.try_loaded().map_or_else(
        || transaction.currency_code.clone(),
        |account| account.currency_code.clone(),
    )
}

pub(crate) fn days_between(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days().abs())
}

/// The candidate the charges (oldest first) make (`CandidateBuilder::build()`).
pub(crate) fn build(
    charges: &[&Transaction],
    frequency: ForecastFrequency,
    confidence: ForecastConfidence,
    fingerprint: Option<String>,
    legs: &HashMap<Uuid, TransferLeg>,
) -> ForecastCandidate {
    let last = charges.last().expect("at least one charge");
    let amount = mean_amount(&charges[charges.len().saturating_sub(AMOUNT_CHARGES)..]);
    let anchor_day = anchor_day(charges);
    let transfer_legs: Vec<&TransferLeg> = charges.iter().filter_map(|charge| legs.get(&charge.id)).collect();
    let is_transfer = transfer_legs.len() * 2 > charges.len();
    let destination_account_id = if is_transfer {
        most_frequent(transfer_legs.iter().map(|leg| leg.counterpart_account_id))
    } else {
        None
    };
    let kind = if is_transfer {
        ForecastSuggestionKind::Transfer
    } else if frequency == ForecastFrequency::Yearly {
        ForecastSuggestionKind::Annual
    } else {
        ForecastSuggestionKind::Recurring
    };

    ForecastCandidate {
        kind,
        account_id: last.account_id,
        currency_code: currency_of(last),
        name: name(last),
        fingerprint,
        category_id: most_frequent(charges.iter().map(|charge| charge.category_id)),
        frequency,
        amount,
        amount_tolerance: tolerance(&charges[charges.len().saturating_sub(TOLERANCE_CHARGES)..], amount),
        anchor_day,
        next_date: next_date(
            last.transaction_date,
            anchor_day,
            frequency.months().expect("a repeating frequency"),
        ),
        last_charged_on: last.transaction_date,
        confidence,
        transaction_ids: charges.iter().map(|charge| charge.id).collect(),
        destination_account_id,
        destination_unknown: is_transfer && destination_account_id.is_none(),
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "minor-unit amounts averaged in floats, as PHP does"
)]
fn mean_amount(charges: &[&Transaction]) -> i64 {
    let sum: i64 = charges.iter().map(|charge| charge.amount).sum();

    round_half_away(sum as f64 / charges.len() as f64) as i64
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a share of a minor-unit amount, as PHP rounds it"
)]
fn tolerance(charges: &[&Transaction], amount: i64) -> i64 {
    let observed = charges
        .iter()
        .map(|charge| (charge.amount - amount).abs())
        .max()
        .unwrap_or(0);

    observed.max(round_half_away(amount.abs() as f64 * MIN_TOLERANCE_SHARE) as i64)
}

/// The median day of the month the charges land on, read across the turn of the month when they
/// straddle it.
fn anchor_day(charges: &[&Transaction]) -> i8 {
    let mut days: Vec<i8> = charges.iter().map(|charge| charge.transaction_date.day()).collect();
    let spread = days.iter().max().unwrap_or(&0) - days.iter().min().unwrap_or(&0);
    if spread > MONTH_TURN_SPREAD {
        days = days
            .into_iter()
            .map(|day| if day <= MONTH_TURN_SPREAD { day + 31 } else { day })
            .collect();
    }
    let median = median_of(days.into_iter().map(i64::from).collect());
    let day = if median > 31 { median - 31 } else { median };

    i8::try_from(day).expect("a day of the month")
}

/// Of the dates on the anchor day in the month before, of and after the last charge, the one
/// nearest to it, moved on by one period.
fn next_date(last_charge: Date, anchor_day: i8, step_months: i32) -> Date {
    let charge_index = i32::from(last_charge.year()) * 12 + i32::from(last_charge.month()) - 1;
    let mut paid_index = charge_index;
    for index in [charge_index - 1, charge_index + 1] {
        if days_between(last_charge, on_day(index, anchor_day))
            < days_between(last_charge, on_day(paid_index, anchor_day))
        {
            paid_index = index;
        }
    }

    on_day(paid_index + step_months, anchor_day)
}

/// The date on `day` of the month `month_index` (year × 12 + month − 1), or its last day when
/// shorter.
fn on_day(month_index: i32, day: i8) -> Date {
    let year = i16::try_from(month_index.div_euclid(12)).expect("a year");
    let month = i8::try_from(month_index.rem_euclid(12) + 1).expect("a month");
    let first = Date::new(year, month, 1).expect("a month");

    Date::new(year, month, day.min(first.days_in_month())).expect("a day of the month")
}

/// The creditor's name, else the description, trimmed of what PHP's `trim()` trims.
fn name(charge: &Transaction) -> String {
    let php_trim = |text: &str| text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).to_owned();
    let creditor = php_trim(charge.creditor_name.as_deref().unwrap_or_default());
    if creditor.is_empty() {
        php_trim(&charge.description)
    } else {
        creditor
    }
}

/// The most frequent value; on a tie, the latest of them (`values` oldest first).
fn most_frequent(values: impl DoubleEndedIterator<Item = Option<Uuid>>) -> Option<Uuid> {
    let mut counts: Vec<(Uuid, usize)> = Vec::new();
    for value in values.rev().flatten() {
        match counts.iter_mut().find(|(seen, _)| *seen == value) {
            Some((_, count)) => *count += 1,
            None => counts.push((value, 1)),
        }
    }
    let highest = counts.iter().map(|(_, count)| *count).max()?;

    counts
        .into_iter()
        .find(|(_, count)| *count == highest)
        .map(|(value, _)| value)
}
