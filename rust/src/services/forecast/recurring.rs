//! The charges the user keeps paying: what the Transactions page's "Recurring charges" panel shows.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::enums::{
    ForecastConfidence, ForecastFrequency, ForecastSuggestionKind, RecurringChargeKind, RecurringChargeKindSource,
    RecurringLinkSource,
};
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{
    Account, ForecastRecurringCharge, ForecastRecurringKind, ForecastRecurringLink, ForecastRecurringView, Transaction,
    User,
};
use crate::services::forecast::calendar::{month_key, month_start, previous_day};
use crate::services::forecast::recurring_created;
use crate::services::forecast::recurring_links::{self, Concept, RecurringLinks, Rejections};
use crate::services::forecast::recurring_matcher::{self, RecurringSuggestion};
use crate::services::forecast::suggestions::{
    ForecastCandidate, annual, build, currency_of, days_between, fingerprint_of, groups, has_stopped, most_frequent,
    name,
};
use crate::services::forecast::transfers::{self, TransferLeg};
use crate::services::forecast::{enum_value, history, median_of, plan};
use crate::support::cache_store::SerializedValues;
use crate::support::money::round_half_away;

/// How far back the history is read: far enough to always hold the last two charges of a yearly
/// payment that is still going.
pub(crate) const HISTORY_MONTHS: i32 = 25;
/// How long the charges worked out for a space are kept.
const KEPT_FOR: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// How many of the latest charges the amount is the median of.
const AMOUNT_CHARGES: usize = 3;
/// How many months a charge's history covers, the month in progress included.
const HISTORY_WINDOW_MONTHS: i32 = 12;
/// How long the panel says that a charge was linked to a new concept.
const CHANGED_CONCEPT_DAYS: i64 = 30;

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

/// A charge the user keeps paying: `amount` what it takes each time, in positive minor units of its
/// account's currency, `monthly` and `yearly` what that comes to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurringCharge {
    pub key: String,
    /// The words that tell its concept, `None` when its charges only share an amount and a day.
    pub fingerprint: Option<String>,
    pub name: String,
    /// What the bank calls its own concept: its name, unless the user gave it another.
    pub concept_name: String,
    /// Whether the user created it, which keeps it listed with what they saved.
    pub created_by_user: bool,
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

    /// The concept the charge is known by, which others can be linked to; `None` without a
    /// fingerprint.
    #[must_use]
    pub fn concept(&self) -> Option<Concept> {
        Some(Concept {
            account_id: self.account_id,
            fingerprint: self.fingerprint.clone()?,
            name: self.concept_name.clone(),
        })
    }
}

/// The charges of a space and the concepts that may be one of them. An empty list is left out: the
/// cache would read it back as an empty object.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    charges: Vec<RecurringCharge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    suggestions: Vec<RecurringSuggestion>,
}

/// The charges the user pays in the space as they were worked out in the last three days, or now:
/// everyday transactions and scheduled syncs don't bring them up to date, [`forget`] does. An empty
/// list is kept too. Working them out links the concepts that are clearly a charge the bank
/// reworded.
///
/// # Errors
///
/// Fails when the charges can't be worked out or kept.
pub async fn kept(user: &User, space_id: Uuid) -> laravel::Result<Vec<RecurringCharge>> {
    Ok(kept_with_suggestions(user, space_id).await?.charges)
}

async fn kept_with_suggestions(user: &User, space_id: Uuid) -> laravel::Result<Kept> {
    let cache = SerializedValues::database()?;
    let key = kept_key(user.id, space_id);
    if let Some(kept) = cache
        .array(&key)
        .await?
        .and_then(|kept| serde_json::from_value(kept).ok())
    {
        return Ok(kept);
    }
    let kept = work_out(user, space_id).await?;
    cache.put_array(&key, &serde_json::to_value(&kept)?, KEPT_FOR).await?;

    Ok(kept)
}

async fn work_out(user: &User, space_id: Uuid) -> laravel::Result<Kept> {
    let today = user.local_today();
    let mut history = History::of_space(user.id, space_id, today).await?;
    let mut matches = recurring_matcher::find(user, space_id, &history, today).await?;
    let mut linked = false;
    for (charge, concept) in &matches.automatic {
        match recurring_links::link(user, space_id, charge, concept, RecurringLinkSource::Auto).await {
            Ok(made) => linked |= made,
            // The charges can be read without it, and the next time it is tried again.
            Err(error) => laravel::report(error),
        }
    }
    if linked {
        history = History::of_space(user.id, space_id, today).await?;
        matches = recurring_matcher::find(user, space_id, &history, today).await?;
    }

    Ok(Kept {
        charges: history.charges(today),
        suggestions: matches.suggestions,
    })
}

/// The charge with `key` a suggestion asks about, which may have left the list already.
///
/// # Errors
///
/// Fails when the charges can't be worked out.
pub async fn suggested_charge(user: &User, space_id: Uuid, key: &str) -> laravel::Result<Option<Concept>> {
    Ok(kept_with_suggestions(user, space_id)
        .await?
        .suggestions
        .into_iter()
        .map(|suggestion| suggestion.charge)
        .find(|charge| charge.key() == key))
}

/// Drops the kept charges of the space, so the next ask works them out again.
///
/// # Errors
///
/// Fails when the cache can't be written.
pub async fn forget(user_id: Uuid, space_id: Uuid) -> laravel::Result<()> {
    SerializedValues::database()?
        .release(&kept_key(user_id, space_id))
        .await
}

/// Bump "v5" when the charge's or the suggestion's fields or the detection change.
fn kept_key(user_id: Uuid, space_id: Uuid) -> String {
    format!("forecast:recurring-charges:v5:{user_id}:{space_id}")
}

/// The charges the user pays out of the forecast's accounts in the space, worked out afresh for a
/// day, the most a month costs first: what repeats, the yearly charges two payments prove and the
/// ones the user created.
///
/// # Errors
///
/// Fails when the accounts, the history or the categories can't be read.
pub async fn for_user(user_id: Uuid, space_id: Uuid, today: Date) -> laravel::Result<Vec<RecurringCharge>> {
    Ok(History::of_space(user_id, space_id, today).await?.charges(today))
}

/// What the charges of a space are worked out from.
pub struct History {
    /// What was paid and received in the forecast's accounts until today, oldest first.
    pub transactions: Vec<Transaction>,
    pub legs: HashMap<Uuid, TransferLeg>,
    pub links: RecurringLinks,
    /// The payments of the created charges from before `transactions`, oldest first.
    pub(super) older: Vec<Transaction>,
    /// The accounts the forecast covers.
    pub(super) account_ids: Vec<Uuid>,
    /// The charges the user created, the ones linked to another since too.
    created: Vec<ForecastRecurringCharge>,
    parents: HashMap<Uuid, Uuid>,
}

impl History {
    pub(super) async fn of_space(user_id: Uuid, space_id: Uuid, today: Date) -> laravel::Result<Self> {
        let settings = plan::settings(user_id, space_id).await?;
        let account_ids: Vec<Uuid> = plan::included(user_id, space_id, &settings)
            .await?
            .iter()
            .map(|account| account.id)
            .collect();
        let from = month_start(today, -HISTORY_MONTHS);
        let transactions = history::transactions(user_id, space_id, from, today, Some(&account_ids)).await?;
        let links = RecurringLinks::of_space(user_id, space_id).await?;
        let created = recurring_created::of_accounts(user_id, space_id, account_ids.clone()).await?;
        let concepts: Vec<(Uuid, &str)> = created
            .iter()
            .flat_map(|charge| {
                links
                    .through(&charge.charge_key)
                    .into_iter()
                    .map(|link| (link.account_id, link.fingerprint.as_str()))
                    .chain([(charge.account_id, charge.fingerprint.as_str())])
            })
            .collect();

        Ok(Self {
            legs: transfers::pair(&transactions),
            transactions,
            older: history::payments_of_concepts(user_id, space_id, previous_day(from), &concepts).await?,
            account_ids,
            created,
            links,
            parents: history::parent_categories(user_id).await?,
        })
    }

    /// The charges that hadn't stopped on `on` and the ones the user created, which never leave the
    /// list, the most a month costs first.
    #[must_use]
    pub fn charges(&self, on: Date) -> Vec<RecurringCharge> {
        let groups = groups(&self.transactions);
        let repeating = |groups: &[(String, Vec<&Transaction>)]| {
            let mut candidates = detect(groups, &self.legs, on);
            candidates.extend(annual(groups, &self.legs, on));
            candidates
        };
        let key_of_group = |(fingerprint, payments): &(String, Vec<&Transaction>)| {
            (payments[0].amount < 0).then(|| RecurringCharge::key_of(payments[0].account_id, fingerprint))
        };
        let mut merged = self.links.merge(groups.clone());
        merged.retain(|group| key_of_group(group).is_none_or(|key| !self.is_created(&key)));
        let mut candidates = repeating(&merged);
        let found: HashSet<String> = candidates.iter().map(key_of_candidate).collect();
        // One linked to another charge is that one's while it is listed.
        let created: Vec<&ForecastRecurringCharge> = self
            .created
            .iter()
            .filter(|charge| {
                !self
                    .links
                    .path(&charge.charge_key)
                    .any(|link| found.contains(&link.charge_key) || self.is_created(&link.charge_key))
            })
            .collect();
        // A linked concept whose later payments don't follow the charge's schedule mustn't take the
        // charge out of the list, where it is unlinked from.
        let mut apart = self.links.apart(groups.clone(), &found);
        apart.retain(|group| {
            key_of_group(group).is_none_or(|key| {
                !created.iter().any(|charge| {
                    charge.charge_key == key || self.links.path(&key).any(|link| link.charge_key == charge.charge_key)
                })
            })
        });
        candidates.extend(repeating(&apart));
        let by_id: HashMap<Uuid, &Transaction> = self
            .transactions
            .iter()
            .map(|transaction| (transaction.id, transaction))
            .collect();

        let mut charges: Vec<RecurringCharge> = candidates
            .iter()
            .filter(|candidate| candidate.amount < 0 && candidate.kind != ForecastSuggestionKind::Transfer)
            .map(|candidate| charge_of(candidate, &by_id, &self.parents, &self.links))
            .collect();
        charges.extend(created.into_iter().map(|charge| self.created_charge(charge, &groups)));
        charges.sort_by(|a, b| b.monthly.cmp(&a.monthly).then_with(|| a.name.cmp(&b.name)));

        charges
    }

    /// Whether the key is a charge's the user created.
    pub(super) fn is_created(&self, key: &str) -> bool {
        self.created.iter().any(|charge| charge.charge_key == key)
    }

    /// One the user created, with every payment of its concepts: the older ones and those of
    /// `transactions`, which come in `groups`.
    fn created_charge(
        &self,
        charge: &ForecastRecurringCharge,
        groups: &[(String, Vec<&Transaction>)],
    ) -> RecurringCharge {
        let links = self.links.through(&charge.charge_key);
        let is_its_own = |account_id: Uuid, fingerprint: &str| {
            account_id == charge.account_id
                && (fingerprint == charge.fingerprint || links.iter().any(|link| link.fingerprint == fingerprint))
        };
        let recent = groups
            .iter()
            .filter(|(fingerprint, payments)| payments[0].amount < 0 && is_its_own(payments[0].account_id, fingerprint))
            .flat_map(|(_, payments)| payments.iter().copied());
        let mut payments: Vec<&Transaction> = self
            .older
            .iter()
            .filter(|payment| is_its_own(payment.account_id, &fingerprint_of(payment)))
            .chain(recent)
            .collect();
        payments.sort_by_key(|payment| (payment.transaction_date, payment.id));

        created_charge(charge, &payments, &self.parents)
    }

    /// The charges with the ones that stopped as far back as the matcher looks.
    pub(super) fn recent_charges(&self, today: Date) -> Vec<RecurringCharge> {
        self.charges(today.saturating_sub(recurring_matcher::LOOK_BACK_DAYS.days()))
    }
}

/// The charge with `key`, if the user still pays it in the space.
///
/// # Errors
///
/// Fails when the charges can't be worked out.
pub async fn find(user: &User, space_id: Uuid, key: &str) -> laravel::Result<Option<RecurringCharge>> {
    Ok(kept(user, space_id).await?.into_iter().find(|charge| charge.key == key))
}

/// The charge with `key` worked out afresh, even if it stopped arriving lately and left the list.
///
/// # Errors
///
/// Fails when the charges can't be worked out.
pub async fn find_recent(user: &User, space_id: Uuid, key: &str) -> laravel::Result<Option<RecurringCharge>> {
    let today = user.local_today();
    let history = History::of_space(user.id, space_id, today).await?;

    Ok(history
        .recent_charges(today)
        .into_iter()
        .find(|charge| charge.key == key))
}

fn charge_of(
    candidate: &ForecastCandidate,
    by_id: &HashMap<Uuid, &Transaction>,
    parents: &HashMap<Uuid, Uuid>,
    links: &RecurringLinks,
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
    let key = key_of_candidate(candidate);
    let name = original_name(candidate, by_id, &links.into_charge(&key)).unwrap_or_else(|| candidate.name.clone());

    RecurringCharge {
        concept_name: name.clone(),
        name,
        created_by_user: false,
        key,
        fingerprint: candidate.fingerprint.clone(),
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

/// A charge as the user saved it: its payments (oldest first) only tell its last one, its category
/// and, when they came after it was saved, its next date.
fn created_charge(
    saved: &ForecastRecurringCharge,
    payments: &[&Transaction],
    parents: &HashMap<Uuid, Uuid>,
) -> RecurringCharge {
    let yearly = saved.amount * i64::from(saved.frequency.per_year().unwrap_or(0));
    let own_latest = payments
        .iter()
        .rfind(|payment| fingerprint_of(payment) == saved.fingerprint);

    RecurringCharge {
        key: saved.charge_key.clone(),
        fingerprint: Some(saved.fingerprint.clone()),
        name: saved.name.clone(),
        concept_name: own_latest.map_or_else(|| saved.name.clone(), |payment| name(payment)),
        created_by_user: true,
        account_id: saved.account_id,
        currency_code: payments
            .last()
            .map_or_else(|| saved.account.currency_code.clone(), |payment| currency_of(payment)),
        category_id: most_frequent(payments.iter().map(|payment| payment.category_id))
            .and_then(|id| parents.get(&id).copied()),
        frequency: saved.frequency,
        amount: saved.amount,
        monthly: monthly_of(yearly),
        yearly,
        last_charged_on: payments
            .last()
            .map_or(saved.last_charged_on, |payment| payment.transaction_date),
        next_charge_on: recurring_created::next_charge(saved, payments),
        transaction_ids: payments.iter().map(|payment| payment.id).collect(),
    }
}

fn key_of_candidate(candidate: &ForecastCandidate) -> String {
    RecurringCharge::key_of(candidate.account_id, &candidate.identity())
}

/// What a charge with linked concepts is called: as its own latest payment, or as it was when the
/// first concept was linked once none are left in the history. `None` without links.
fn original_name(
    candidate: &ForecastCandidate,
    by_id: &HashMap<Uuid, &Transaction>,
    links: &[&ForecastRecurringLink],
) -> Option<String> {
    let linked_to_it = links
        .iter()
        .find(|link| Some(&link.charge_fingerprint) == candidate.fingerprint.as_ref())?;
    let own_latest = candidate
        .transaction_ids
        .iter()
        .rev()
        .filter_map(|id| by_id.get(id))
        .find(|charge| fingerprint_of(charge) == linked_to_it.charge_fingerprint);

    Some(own_latest.map_or_else(|| linked_to_it.charge_name.clone(), |charge| name(charge)))
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a yearly amount in minor units, far below 2^52"
)]
fn monthly_of(yearly: i64) -> i64 {
    round_half_away(yearly as f64 / 12.0) as i64
}

/// The lines the history repeats on a schedule: each fingerprint's charges, then the charges
/// without one clustered by amount and day of the month. The incoming side of a transfer between
/// the user's accounts is left out. Public because the recurring detector tests call it with the
/// history they built.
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

#[allow(clippy::cast_precision_loss, reason = "minor-unit amounts, far below 2^52")]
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
#[allow(clippy::cast_precision_loss, reason = "a small count of gaps")]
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
#[allow(clippy::cast_precision_loss, reason = "minor-unit amounts, far below 2^52")]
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

/// The panel's charges with what the user made of them, what they cost by currency, the new concepts
/// that may be one of them, how much is still to review, and apart, so they can be restored, the
/// charges the user said are not recurring.
///
/// # Errors
///
/// Fails when the charges, the accounts or the user's kinds and views can't be read.
pub async fn present(user: &User, space_id: Uuid) -> laravel::Result<Value> {
    let Kept { charges, suggestions } = kept_with_suggestions(user, space_id).await?;
    let account_ids: Vec<Uuid> = charges
        .iter()
        .map(|charge| charge.account_id)
        .chain(suggestions.iter().map(|suggestion| suggestion.charge.account_id))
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
    let names: HashMap<String, String> = charges
        .iter()
        .map(|charge| (charge.key.clone(), charge.name.clone()))
        .collect();
    let is_dismissed = |key: &str| kinds.get(key).and_then(|kind| kind.kind) == Some(RecurringChargeKind::NotRecurring);
    let (dismissed, charges): (Vec<RecurringCharge>, Vec<RecurringCharge>) = charges
        .into_iter()
        .filter(|charge| account_names.contains_key(&charge.account_id))
        .partition(|charge| is_dismissed(&charge.key));
    let suggestions: Vec<Value> = still_open(user.id, space_id, suggestions)
        .await?
        .iter()
        .filter(|suggestion| !is_dismissed(&suggestion.charge.key()) && !is_dismissed(&suggestion.concept.key()))
        .filter_map(|suggestion| {
            let account_name = account_names.get(&suggestion.charge.account_id)?;
            Some(json!({
                "chargeKey": suggestion.charge.key(),
                "chargeName": names.get(&suggestion.charge.key()).unwrap_or(&suggestion.charge.name),
                "accountName": account_name,
                "currencyCode": suggestion.currency_code,
                "chargeAmount": suggestion.charge_amount,
                "chargeLastDate": suggestion.charge_last_date,
                "transactionId": suggestion.transaction_id,
                "conceptName": suggestion.concept.name,
                "amount": suggestion.amount,
                "date": suggestion.date,
                "reason": suggestion.reason,
            }))
        })
        .collect();
    let seen = seen_keys(user.id, space_id, &charges).await?;
    let changed = changed_concepts(user.id, space_id, &charges).await?;

    let mut unreviewed = suggestions.len();
    let presented: Vec<Value> = charges
        .iter()
        .map(|charge| {
            let kind = kinds.get(&charge.key);
            let is_new = !charge.created_by_user && !seen.contains(&charge.key);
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
                "changedConcept": changed.get(&charge.key),
                "createdByUser": charge.created_by_user,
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
        "suggestions": suggestions,
        "unreviewedCount": unreviewed,
    }))
}

/// Keeps what the user said a charge is, over whatever the AI did; `None` leaves it unclassified.
///
/// # Errors
///
/// Fails when the kind can't be stored.
pub async fn set_kind(
    user_id: Uuid,
    space_id: Uuid,
    charge_key: &str,
    kind: Option<RecurringChargeKind>,
) -> laravel::Result<()> {
    ForecastRecurringKind::update_or_create(
        ForecastRecurringKind::user_id.eq(user_id)
            & ForecastRecurringKind::space_id.eq(Some(space_id))
            & ForecastRecurringKind::charge_key.eq(charge_key),
        create!(ForecastRecurringKind {
            kind: kind,
            source: RecurringChargeKindSource::User,
            ..
        }),
    )
    .await?;

    Ok(())
}

/// The suggestions without the ones answered, or whose payment was deleted, since they were kept.
async fn still_open(
    user_id: Uuid,
    space_id: Uuid,
    mut suggestions: Vec<RecurringSuggestion>,
) -> laravel::Result<Vec<RecurringSuggestion>> {
    if suggestions.is_empty() {
        return Ok(suggestions);
    }
    let links = RecurringLinks::of_space(user_id, space_id).await?;
    let rejections = Rejections::of_space(user_id, space_id).await?;
    let ids: Vec<Uuid> = suggestions.iter().map(|suggestion| suggestion.transaction_id).collect();
    let payments: HashSet<Uuid> = Transaction::query()
        .filter(Transaction::id.is_in(ids) & Transaction::not_deleted())
        .pluck(Transaction::id)
        .await?
        .into_iter()
        .collect();
    suggestions.retain(|suggestion| {
        let (charge, concept) = (suggestion.charge.key(), suggestion.concept.key());
        payments.contains(&suggestion.transaction_id)
            && links.root_key(&concept) == concept
            && !rejections.has(&links, &charge, &concept)
    });

    Ok(suggestions)
}

/// The concept last linked to each charge by itself, by the charge's key, while it is news.
async fn changed_concepts(
    user_id: Uuid,
    space_id: Uuid,
    charges: &[RecurringCharge],
) -> laravel::Result<HashMap<String, Value>> {
    let links = RecurringLinks::of_space(user_id, space_id).await?;
    let news_since = laravel::now().timestamp() - (CHANGED_CONCEPT_DAYS * 24).hours();
    let mut changed = HashMap::new();
    for charge in charges {
        let Some(link) = links
            .into_charge(&charge.key)
            .into_iter()
            .rfind(|link| link.source == RecurringLinkSource::Auto && link.created_at > Some(news_since))
        else {
            continue;
        };
        let since = Transaction::query()
            .filter(Transaction::id.is_in(charge.transaction_ids.clone()) & Transaction::not_deleted())
            .get()
            .await?
            .iter()
            .filter(|payment| fingerprint_of(payment) == link.fingerprint)
            .map(|payment| payment.transaction_date)
            .min();
        if let Some(since) = since {
            changed.insert(
                charge.key.clone(),
                json!({ "linkId": link.id, "name": link.name, "since": since }),
            );
        }
    }

    Ok(changed)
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
/// shows its payments. With them, the concepts it is made of, its own first, and whether more can
/// be linked.
///
/// # Errors
///
/// Fails when the transactions or the links can't be read.
pub async fn history_of(user: &User, space_id: Uuid, charge: &RecurringCharge) -> laravel::Result<Value> {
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
    let average = average_of(&months, charge.frequency);

    let links = RecurringLinks::of_space(user.id, space_id).await?;
    // One linked to another charge that is listed apart takes none: they would go to that one.
    let can_link = charge.fingerprint.is_some() && links.root_key(&charge.key) == charge.key;
    let links = links.into_charge(&charge.key);
    let link_ids: Vec<Option<Uuid>> = transactions
        .iter()
        .map(|transaction| {
            let fingerprint = fingerprint_of(transaction);
            links
                .iter()
                .find(|link| link.fingerprint == fingerprint)
                .map(|link| link.id)
        })
        .collect();
    let concept = |link: Option<&ForecastRecurringLink>| {
        let id = link.map(|link| link.id);
        // Newest first, as the transactions.
        let dates: Vec<Date> = transactions
            .iter()
            .zip(&link_ids)
            .filter(|(_, link_id)| **link_id == id)
            .map(|(transaction, _)| transaction.transaction_date)
            .collect();
        json!({
            "id": id,
            "name": link.map_or(&charge.concept_name, |link| &link.name),
            "firstDate": dates.last(),
            "lastDate": dates.first(),
            "count": dates.len(),
            "source": link.map(|link| enum_value(&link.source)),
        })
    };

    Ok(json!({
        "months": months,
        "concepts": std::iter::once(None)
            .chain(links.iter().copied().map(Some))
            .map(concept)
            .collect::<Vec<_>>(),
        "canLinkConcepts": can_link,
        "createdByUser": charge.created_by_user,
        "transactions": transactions.iter().zip(&link_ids).map(|(transaction, link_id)| json!({
            "id": transaction.id,
            "linkId": link_id,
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
    count: usize,
}

/// What a charge comes to a month over `months`, the last one in progress; 0 without payments. Each
/// payment covers its period from its month on, or from where the one before ends when it lands
/// early, and a month counts once it is over or covered. A weekly charge's month in progress is
/// partial, so it only counts when there is no other.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a sum of minor units over a few months, far below 2^52"
)]
fn average_of(months: &[HistoryMonth], frequency: ForecastFrequency) -> i64 {
    let paid = |month: &HistoryMonth| month.count > 0;
    let (Some(first), Some(last)) = (months.iter().position(paid), months.iter().rposition(paid)) else {
        return 0;
    };
    let finished = months.len() - 1;
    let (paid_until, covered_until) = match frequency.months() {
        Some(period) => {
            let period = period.unsigned_abs() as usize;
            let payments: usize = months.iter().map(|month| month.count).sum();
            let covered_by_count = (first + payments * period).min(months.len());
            (months.len(), finished.max(last + period).max(covered_by_count))
        }
        None => (finished.max(first + 1), finished.max(first + 1)),
    };
    let total: i64 = months[first..paid_until].iter().map(|month| month.amount).sum();

    round_half_away(total as f64 / (covered_until - first) as f64) as i64
}
