//! Pairs a real transaction with the forecast occurrence it paid (`ForecastMatcher`).
//!
//! The candidates are the occurrences of the owner's live lines on the transaction's account, or on
//! the destination account of a transfer, whose expected date is within the line's
//! `date_window_days` of the transaction, whose amount on that account is within the line's
//! `amount_tolerance`, and whose recognition rule (`match_rules_json`) matches the transaction. A
//! line without a rule is recognised by amount and date alone, and so is the receiving leg of a
//! transfer, since the rule describes the sending one.
//!
//! An occurrence takes one transaction per account (any number for a line made of several
//! payments), and a transaction pays one occurrence. The closest free occurrence wins, by date and
//! then by amount; when two are equally close the transaction is left unmatched for the user to
//! pair. A pairing the user made themselves stands, unless the transaction moved to an account the
//! line does not touch.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use laravel::cache;
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::enums::ForecastMatchedBy;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{ForecastItem, ForecastMatch, Transaction};
use crate::services::automation_rules::{EagerLoads, conditions_hold};
use crate::services::forecast::occurrences::{self, ExpandableItem, Occurrence};

/// How long a pairing on one account holds the account's lock, and how long another waits for it.
const LOCK_SECONDS: i64 = 10;
const LOCK_WAIT_SECONDS: i64 = 5;

/// An occurrence a transaction could pay (`Data\MatchCandidate`): how far it is in days and in
/// amount, and the deviation the match would store (actual minus expected, signed from the line's
/// own account).
#[derive(Clone, Copy, Debug)]
struct Candidate {
    item_id: Uuid,
    occurrence_date: Date,
    date_distance: i64,
    amount_distance: i64,
    deviation: i64,
}

impl Candidate {
    /// Closer in date first, then in amount.
    fn rank(&self) -> (i64, i64) {
        (self.date_distance, self.amount_distance)
    }
}

/// Matches transactions, reading each owner's live lines once for the lifetime of the matcher, so
/// matching a batch reads them once. Made fresh for each job, as PHP resolves it: one kept longer
/// would match against lines that changed since.
#[derive(Default)]
pub struct ForecastMatcher {
    items_by_user: HashMap<Uuid, Vec<ForecastItem>>,
}

impl ForecastMatcher {
    /// Matches the transaction again from scratch, dropping an automatic pairing that no longer
    /// holds (`match()`).
    ///
    /// # Errors
    ///
    /// Fails when the rows can't be read or written, or the account's lock isn't free in time.
    pub async fn rematch(&mut self, transaction_id: Uuid) -> laravel::Result<Option<ForecastMatch>> {
        let Some(transaction) = fresh(transaction_id).await? else {
            return Ok(None);
        };
        let existing = ForecastMatch::query()
            .filter(ForecastMatch::transaction_id.eq(transaction.id))
            .first()
            .await?;

        if let Some(existing) = existing {
            if existing.matched_by == ForecastMatchedBy::User && still_moves_line(&existing, &transaction).await? {
                return Ok(Some(existing));
            }
            ForecastMatch::query()
                .filter(ForecastMatch::id.eq(existing.id))
                .delete()
                .await?;
        }

        self.pair(&transaction).await
    }

    /// Matches each transaction that has no pairing yet, and says how many were matched
    /// (`matchUnmatched()`).
    ///
    /// # Errors
    ///
    /// Fails as [`Self::rematch`] does.
    pub async fn match_unmatched(&mut self, transactions: &[Transaction]) -> laravel::Result<usize> {
        let mut matched = 0;
        for transaction in transactions {
            let paired = ForecastMatch::query()
                .filter(ForecastMatch::transaction_id.eq(transaction.id))
                .exists()
                .await?;
            if !paired && self.pair(transaction).await?.is_some() {
                matched += 1;
            }
        }

        Ok(matched)
    }

    /// Pairs a transaction that has no pairing. Whether an occurrence is free is read and then
    /// written, so pairings on one account are made one at a time.
    async fn pair(&mut self, transaction: &Transaction) -> laravel::Result<Option<ForecastMatch>> {
        if transaction.deleted_at.is_some() || transaction.amount == 0 {
            return Ok(None);
        }
        let items = self.items_for(transaction).await?;
        let lock = cache::lock(
            &format!("forecast-match:{}", transaction.account_id),
            LOCK_SECONDS.seconds(),
        )?;

        lock.block(LOCK_WAIT_SECONDS.seconds())
            .get(|| async move {
                match best_candidate(transaction, &items).await? {
                    Some(candidate) => store(transaction, candidate).await.map(Some),
                    None => Ok(None),
                }
            })
            .await
    }

    /// The owner's live lines that move the transaction's account.
    async fn items_for(&mut self, transaction: &Transaction) -> laravel::Result<Vec<ForecastItem>> {
        if let Entry::Vacant(slot) = self.items_by_user.entry(transaction.user_id) {
            slot.insert(
                ForecastItem::query()
                    .filter(
                        ForecastItem::user_id.eq(transaction.user_id)
                            & ForecastItem::not_deleted()
                            & ForecastItem::not_archived(),
                    )
                    .with((ForecastItem::versions_by_date(), ForecastItem::overrides))
                    .get()
                    .await?,
            );
        }

        Ok(self.items_by_user[&transaction.user_id]
            .iter()
            .filter(|item| {
                item.account_id == transaction.account_id || item.destination_account_id == Some(transaction.account_id)
            })
            .cloned()
            .collect())
    }
}

/// A deleted transaction pays nothing, so its pairing goes whoever made it (`unmatch()`).
///
/// # Errors
///
/// Fails when the pairing can't be deleted.
pub async fn unmatch(transaction_id: Uuid) -> laravel::Result<()> {
    ForecastMatch::query()
        .filter(ForecastMatch::transaction_id.eq(transaction_id))
        .delete()
        .await?;

    Ok(())
}

/// The transaction as it stands, deleted or not, with what a recognition rule reads: PHP restores
/// the queued model afresh and loads its relations as the rule asks for them.
async fn fresh(transaction_id: Uuid) -> laravel::Result<Option<Transaction>> {
    EagerLoads::ALL
        .on(Transaction::query().filter(Transaction::id.eq(transaction_id)))
        .first()
        .await
}

/// The transactions with `ids`, deleted or not, with what a recognition rule reads.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn transactions_to_match(ids: &[Uuid], owners: &[Uuid]) -> laravel::Result<Vec<Transaction>> {
    EagerLoads::ALL
        .on(Transaction::query()
            .filter(Transaction::id.is_in(ids.to_vec()) & Transaction::user_id.is_in(owners.to_vec())))
        .order_by(Transaction::id)
        .get()
        .await
}

/// A user's pairing stands until the transaction moves to an account the line does not touch.
async fn still_moves_line(existing: &ForecastMatch, transaction: &Transaction) -> laravel::Result<bool> {
    let item = ForecastItem::query()
        .filter(ForecastItem::id.eq(existing.forecast_item_id) & ForecastItem::not_deleted())
        .first()
        .await?;

    Ok(item.is_some_and(|item| {
        item.account_id == transaction.account_id || item.destination_account_id == Some(transaction.account_id)
    }))
}

async fn best_candidate(transaction: &Transaction, items: &[ForecastItem]) -> laravel::Result<Option<Candidate>> {
    if items.is_empty() {
        return Ok(None);
    }
    let mut candidates = candidates(transaction, items).await?;
    candidates.sort_by_key(Candidate::rank);

    Ok(match candidates.as_slice() {
        [] => None,
        [first, second, ..] if first.rank() == second.rank() => None,
        [first, ..] => Some(*first),
    })
}

async fn candidates(transaction: &Transaction, items: &[ForecastItem]) -> laravel::Result<Vec<Candidate>> {
    let date = transaction.transaction_date;
    let widest = i64::from(items.iter().map(|item| item.date_window_days).max().unwrap_or(0));
    let expandable: Vec<ExpandableItem> = items.iter().map(ExpandableItem::from_model).collect();
    let occurrences = occurrences::expand(
        &expandable,
        date.saturating_sub(widest.days()),
        date.saturating_add(widest.days()),
    );
    let taken = taken_occurrences(transaction, items).await?;
    let by_id: HashMap<String, &ForecastItem> = items.iter().map(|item| (item.id.to_string(), item)).collect();

    Ok(occurrences
        .iter()
        .filter(|occurrence| !taken.contains(&(occurrence.item_id.clone(), occurrence.occurrence_date)))
        .filter_map(|occurrence| candidate(transaction, by_id.get(&occurrence.item_id)?, occurrence))
        .collect())
}

fn candidate(transaction: &Transaction, item: &ForecastItem, occurrence: &Occurrence) -> Option<Candidate> {
    let is_sending_leg = occurrence.account_id == transaction.account_id.to_string();
    let actual = if is_sending_leg {
        transaction.amount
    } else {
        -transaction.amount
    };
    let deviation = actual - occurrence.amount;
    let date_distance = (occurrence.date - transaction.transaction_date).get_days().abs().into();

    if date_distance > i64::from(item.date_window_days) || deviation.abs() > item.amount_tolerance {
        return None;
    }
    if is_sending_leg && !rule_matches(item, transaction) {
        return None;
    }

    Some(Candidate {
        item_id: item.id,
        occurrence_date: occurrence.occurrence_date,
        date_distance,
        amount_distance: deviation.abs(),
        deviation,
    })
}

/// A line without a rule (`empty()`: none, or an empty one) is recognised by amount and date alone.
fn rule_matches(item: &ForecastItem, transaction: &Transaction) -> bool {
    match &item.match_rules_json {
        None => true,
        Some(rules) if is_empty(rules) => true,
        Some(rules) => conditions_hold(rules, transaction),
    }
}

/// PHP's `empty()` on the decoded rule.
fn is_empty(rules: &serde_json::Value) -> bool {
    match rules {
        serde_json::Value::Null => true,
        serde_json::Value::Array(list) => list.is_empty(),
        serde_json::Value::Object(map) => map.is_empty(),
        serde_json::Value::Bool(value) => !value,
        serde_json::Value::String(text) => text.is_empty() || text == "0",
        serde_json::Value::Number(number) => number.as_f64() == Some(0.0),
    }
}

/// The occurrences of these lines another live transaction on the same account already paid. A
/// line made of several payments takes one transaction per payment, so its occurrences are never
/// full.
async fn taken_occurrences(
    transaction: &Transaction,
    items: &[ForecastItem],
) -> laravel::Result<HashSet<(String, Date)>> {
    let single: Vec<Uuid> = items
        .iter()
        .filter(|item| !item.takes_several_payments())
        .map(|item| item.id)
        .collect();
    let matches = ForecastMatch::query()
        .filter(
            ForecastMatch::forecast_item_id.is_in(single)
                & ForecastMatch::transaction_id.ne(transaction.id)
                & ForecastMatch::transaction
                    .exists_where(Transaction::account_id.eq(transaction.account_id) & Transaction::not_deleted()),
        )
        .get()
        .await?;

    Ok(matches
        .into_iter()
        .map(|taken| (taken.forecast_item_id.to_string(), taken.occurrence_date))
        .collect())
}

/// A concurrent run may have paired the transaction first: its pairing is kept.
async fn store(transaction: &Transaction, candidate: Candidate) -> laravel::Result<ForecastMatch> {
    let created = create!(ForecastMatch {
        forecast_item_id: candidate.item_id,
        occurrence_date: candidate.occurrence_date,
        transaction_id: transaction.id,
        matched_by: ForecastMatchedBy::Auto,
        deviation: candidate.deviation,
    })
    .await;

    match created {
        Err(error) if db::is_unique_violation(&error) => ForecastMatch::query()
            .filter(ForecastMatch::transaction_id.eq(transaction.id))
            .first()
            .await?
            .ok_or(error),
        result => result,
    }
}
