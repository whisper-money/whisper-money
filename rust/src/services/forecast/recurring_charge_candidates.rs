//! The recurring charges a user can pick from to add a transaction to one.

use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::models::{Transaction, User};
use crate::services::forecast::recurring::{History, RecurringCharge};
use crate::services::forecast::recurring_link_candidates::{MatchReason, source_text};
use crate::services::forecast::recurring_links::{Concept, Rejections};
use crate::services::forecast::recurring_matcher;
use crate::services::forecast::suggestions::not_recurring_keys;

/// What adding the transaction would link, and the charges of its account that take it, the most a
/// month costs first, with the one it looks like apart. The ones that stopped arriving lately are
/// there too: that is when someone comes looking for them. Nothing for a transaction without a
/// concept, which no charge takes.
///
/// # Errors
///
/// Fails when the history, the links or the user's answers can't be read.
pub async fn present(user: &User, space_id: Uuid, transaction: &Transaction) -> laravel::Result<Value> {
    let Some(concept) = Concept::of(transaction) else {
        return Ok(json!({ "concept": null, "match": null, "others": [] }));
    };

    let today = user.local_today();
    let history = History::of_space(user.id, space_id, today).await?;
    let links = &history.links;
    let key = concept.key();
    let current = links.root_key(&key);
    let not_recurring = not_recurring_keys(user.id, space_id).await?;
    let mut charges = history.recent_charges(today);
    charges.retain(|charge| {
        charge.account_id == concept.account_id
            && charge.fingerprint.is_some()
            && charge.key != current
            // One listed apart from the charge it is linked to takes none.
            && links.root_key(&charge.key) == charge.key
            && !not_recurring.contains(&charge.key)
    });
    let likely =
        recurring_matcher::likely_charge(&history, &Rejections::of_space(user.id, space_id).await?, &key, today);
    let matched = likely.and_then(|(key, same_amount)| {
        let position = charges.iter().position(|charge| charge.key == key)?;
        let mut matched = present_charge(&charges.remove(position));
        matched["reason"] = json!(if same_amount {
            MatchReason::SameAmount
        } else {
            MatchReason::SimilarAmount
        });
        Some(matched)
    });
    // The ones that share its concept or are linked to it.
    let joining = history
        .transactions
        .iter()
        .filter_map(Concept::of)
        .map(|other| other.key())
        .filter(|other| *other == key || links.root_key(other) == key)
        .count();

    Ok(json!({
        "concept": {
            "sourceText": source_text(transaction),
            // One older than the history isn't in it.
            "count": joining.max(1),
            // The listed charge it is in now, and whether by a link, which undoing a new one brings back.
            "charge": history
                .charges(today)
                .iter()
                .find(|charge| {
                    charge.transaction_ids.contains(&transaction.id) && !not_recurring.contains(&charge.key)
                })
                .map(|charge| json!({ "key": charge.key, "name": charge.name, "isLinked": charge.key != key })),
        },
        "match": matched,
        "others": charges.iter().map(present_charge).collect::<Vec<_>>(),
    }))
}

fn present_charge(charge: &RecurringCharge) -> Value {
    json!({
        "key": charge.key,
        "name": charge.name,
        "frequency": charge.frequency,
        "amount": charge.amount,
        "currencyCode": charge.currency_code,
        "lastChargedOn": charge.last_charged_on,
    })
}
