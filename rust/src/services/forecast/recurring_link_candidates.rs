//! The payments a user can pick from to add a concept to a recurring charge by hand.

use std::collections::{HashMap, HashSet};

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::models::{Transaction, User};
use crate::services::forecast::calendar::month_start;
use crate::services::forecast::history;
use crate::services::forecast::recurring::{HISTORY_MONTHS, RecurringCharge};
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
enum MatchReason {
    SameAmount,
    SimilarAmount,
}

/// A payment of the account that isn't the charge's.
struct Candidate<'a> {
    transaction: &'a Transaction,
    concept: Concept,
}

/// The payments in the history of each concept, and when the first was.
struct Paid {
    count: usize,
    since: Date,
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
    let transactions = history::transactions(
        user.id,
        space_id,
        month_start(today, -HISTORY_MONTHS),
        today,
        Some(&[charge.account_id]),
    )
    .await?;
    let links = RecurringLinks::of_space(user.id, space_id).await?;
    let mut candidates: Vec<Candidate> = transactions
        .iter()
        .rev()
        .filter_map(|transaction| {
            let concept = Concept::of(transaction)?;
            (links.root_key(&concept.key()) != charge.key).then_some(Candidate { transaction, concept })
        })
        .collect();
    // Before the search: linking adds every payment of the concept, listed or not.
    let paid = paid_by_concept(&candidates);

    if let Some(found) = found(user, charge.account_id, search).await? {
        candidates.retain(|candidate| found.contains(&candidate.transaction.id));
    }
    let best = best_match(&candidates, charge, &paid);
    let present = |candidate: &Candidate| {
        json!({
            "id": candidate.transaction.id,
            "date": candidate.transaction.transaction_date,
            "name": candidate.concept.name,
            "description": candidate.transaction.description,
            "amount": candidate.transaction.amount,
            "currencyCode": candidate.transaction.currency_code,
            "count": paid[&candidate.concept.fingerprint].count,
        })
    };

    Ok(json!({
        "match": best.map(|(index, reason)| {
            let mut best = present(&candidates[index]);
            best["reason"] = json!(reason);
            best
        }),
        "others": candidates
            .iter()
            .enumerate()
            .filter(|(index, _)| best.is_none_or(|(best, _)| best != *index))
            .take(LISTED)
            .map(|(_, candidate)| present(candidate))
            .collect::<Vec<_>>(),
    }))
}

fn paid_by_concept(newest_first: &[Candidate]) -> HashMap<String, Paid> {
    let mut paid: HashMap<String, Paid> = HashMap::new();
    for candidate in newest_first {
        let since = candidate.transaction.transaction_date;
        paid.entry(candidate.concept.fingerprint.clone())
            .and_modify(|paid| {
                paid.count += 1;
                paid.since = since;
            })
            .or_insert(Paid { count: 1, since });
    }

    paid
}

/// The account's transactions the search finds, as the Transactions page's does; `None` without one.
async fn found(user: &User, account_id: Uuid, search: &str) -> laravel::Result<Option<HashSet<Uuid>>> {
    let search = search.trim();
    if search.is_empty() {
        return Ok(None);
    }
    let filters = TransactionFilters {
        user_id: user.id,
        account_ids: vec![account_id],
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
    candidates: &[Candidate],
    charge: &RecurringCharge,
    paid: &HashMap<String, Paid>,
) -> Option<(usize, MatchReason)> {
    candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| paid[&candidate.concept.fingerprint].since > charge.last_charged_on)
        .map(|(index, candidate)| {
            let transaction = candidate.transaction;
            let amount_gap = (transaction.amount.abs() - charge.amount).abs();
            let day_gap = days_between(transaction.transaction_date, charge.next_charge_on);
            (amount_gap, day_gap, index)
        })
        .filter(|(amount_gap, day_gap, _)| amount_gap * AMOUNT_SHARE <= charge.amount && *day_gap <= DUE_DAYS)
        .min()
        .map(|(amount_gap, _, index)| {
            let reason = if amount_gap == 0 {
                MatchReason::SameAmount
            } else {
                MatchReason::SimilarAmount
            };
            (index, reason)
        })
}
