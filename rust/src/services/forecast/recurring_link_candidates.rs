//! The payments a user can pick from to add a concept to a recurring charge by hand.

use std::collections::HashSet;

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::models::{Transaction, User};
use crate::services::forecast::calendar::month_start;
use crate::services::forecast::history;
use crate::services::forecast::recurring::{self, HISTORY_MONTHS, RecurringCharge};
use crate::services::forecast::recurring_links::{Concept, RecurringLinks};
use crate::services::forecast::suggestions::days_between;
use crate::services::transaction_filters::TransactionFilters;

/// How many payments are listed besides the best match: older ones are found by searching.
const LISTED: usize = 30;
/// How far from the day it is due the best match can be paid.
const DUE_DAYS: i64 = 3;
/// How far from the charge's amount the best match can be, as one part in this many.
const AMOUNT_SHARE: i64 = 10;

/// Why a payment looks like the charge's next one.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MatchReason {
    SameAmount,
    SimilarAmount,
}

/// A payment of the account that isn't the charge's.
struct Candidate<'a> {
    transaction: &'a Transaction,
    concept: Concept,
    key: String,
    /// The charge the concept is linked to now, or its own key.
    root: String,
}

impl Candidate<'_> {
    /// Whether adding `picked` adds this one too: it shares its concept or is linked to it.
    fn joins_with(&self, picked: &Self) -> bool {
        self.key == picked.key || self.root == picked.key
    }
}

/// The account's payments that can be added to the charge, newest first, with the one that looks
/// like its next payment apart. Nothing for a charge without a concept, which takes no others.
///
/// # Errors
///
/// Fails when the history or the links can't be read.
pub async fn present(user: &User, space_id: Uuid, charge: &RecurringCharge, search: &str) -> laravel::Result<Value> {
    if charge.concept().is_none() {
        return Ok(json!({ "match": null, "others": [] }));
    }

    let today = user.local_today();
    let from = month_start(today, -HISTORY_MONTHS);
    let transactions = history::transactions(user.id, space_id, from, today, Some(&[charge.account_id])).await?;
    let links = RecurringLinks::of_space(user.id, space_id).await?;
    let charge_root = links.root_key(&charge.key);
    let candidates: Vec<Candidate> = transactions
        .iter()
        .rev()
        .filter_map(|transaction| {
            let concept = Concept::of(transaction)?;
            let key = concept.key();
            let root = links.root_key(&key).to_owned();
            (root != charge_root).then_some(Candidate {
                transaction,
                concept,
                key,
                root,
            })
        })
        .collect();
    let found = found(user, charge.account_id, from, search).await?;
    let listed: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| {
            found
                .as_ref()
                .is_none_or(|found| found.contains(&candidate.transaction.id))
        })
        .collect();
    let best = best_match(&listed, charge, &candidates);
    let charges = recurring::kept(user, space_id).await?;
    let present = |candidate: &Candidate| {
        json!({
            "id": candidate.transaction.id,
            "date": candidate.transaction.transaction_date,
            "name": candidate.concept.name,
            "description": candidate.transaction.description,
            // What the next ones are recognized by, whatever the user renamed this one to.
            "sourceText": source_text(candidate.transaction),
            "chargeName": charges
                .iter()
                .find(|other| other.transaction_ids.contains(&candidate.transaction.id))
                .map(|other| &other.name),
            "amount": candidate.transaction.amount,
            "currencyCode": candidate.transaction.currency_code,
            // Of all of them, not only what the search found.
            "count": candidates.iter().filter(|other| other.joins_with(candidate)).count(),
        })
    };

    Ok(json!({
        "match": best.map(|(index, reason)| {
            let mut best = present(listed[index]);
            best["reason"] = json!(reason);
            best
        }),
        "others": listed
            .iter()
            .enumerate()
            .filter(|(index, _)| best.is_none_or(|(best, _)| best != *index))
            .take(LISTED)
            .map(|(_, candidate)| present(candidate))
            .collect::<Vec<_>>(),
    }))
}

/// The text the bank sent that the concept is taken from: the creditor, else the description.
pub(super) fn source_text(transaction: &Transaction) -> &str {
    transaction
        .creditor_name
        .as_deref()
        .map(str::trim)
        .filter(|creditor| !creditor.is_empty())
        .unwrap_or_else(|| transaction.source_text())
}

/// The account's transactions the search finds, as the Transactions page's does; `None` without one.
async fn found(user: &User, account_id: Uuid, from: Date, search: &str) -> laravel::Result<Option<HashSet<Uuid>>> {
    let search = search.trim();
    if search.is_empty() {
        return Ok(None);
    }
    let filters = TransactionFilters {
        user_id: user.id,
        account_ids: vec![account_id],
        date_from: Some(from.to_string()),
        search: Some(search.to_owned()),
        ..TransactionFilters::default()
    };

    Ok(Some(
        Transaction::query()
            .filter(filters.matching().await?)
            .pluck(Transaction::id)
            .await?
            .into_iter()
            .collect(),
    ))
}

/// The payment closest to the charge's amount, then to the day it is due, among the concepts first
/// paid after the charge's last payment: one paid before is something else.
fn best_match(
    listed: &[&Candidate],
    charge: &RecurringCharge,
    candidates: &[Candidate],
) -> Option<(usize, MatchReason)> {
    let is_new = |picked: &Candidate| {
        candidates
            .iter()
            .filter(|other| other.joins_with(picked))
            .all(|other| other.transaction.transaction_date > charge.last_charged_on)
    };
    let (amount_gap, _, index) = listed
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let transaction = candidate.transaction;
            let amount_gap = (transaction.amount.abs() - charge.amount).abs();
            let day_gap = days_between(transaction.transaction_date, charge.next_charge_on);
            (amount_gap, day_gap, index)
        })
        .filter(|(amount_gap, day_gap, index)| {
            amount_gap * AMOUNT_SHARE <= charge.amount && *day_gap <= DUE_DAYS && is_new(listed[*index])
        })
        .min()?;
    let reason = if amount_gap == 0 {
        MatchReason::SameAmount
    } else {
        MatchReason::SimilarAmount
    };

    Some((index, reason))
}
