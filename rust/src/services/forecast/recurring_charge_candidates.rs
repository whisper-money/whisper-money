//! The recurring charges a user can pick from to add a transaction to one.

use laravel::str::Uuid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::models::{Transaction, User};
use crate::services::forecast::plan;
use crate::services::forecast::recurring::{History, RecurringCharge};
use crate::services::forecast::recurring_link_candidates::{MatchReason, source_text};
use crate::services::forecast::recurring_links::{Concept, Rejections};
use crate::services::forecast::recurring_matcher;
use crate::services::forecast::suggestions::not_recurring_keys;

/// Why no charge can take a transaction.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Unavailable {
    /// Its charges are worked out while the user is in that space.
    OtherSpace,
    NoConcept,
    /// The forecast leaves its account out, and no charge is looked for there.
    AccountLeftOut,
    /// Older than the history, with no later payment under its concept.
    OutOfHistory,
}

/// What adding the transaction would link, and the charges of its account that take it, the most a
/// month costs first, with the one it looks like apart. The ones that stopped arriving lately are
/// there too: that is when someone comes looking for them.
///
/// # Errors
///
/// Fails when the history, the links or the user's answers can't be read.
pub async fn present(user: &User, space_id: Uuid, transaction: &Transaction) -> laravel::Result<Value> {
    if transaction.space_id != Some(space_id) {
        return Ok(nothing(Unavailable::OtherSpace));
    }
    let Some(concept) = Concept::of(transaction) else {
        return Ok(nothing(Unavailable::NoConcept));
    };
    let settings = plan::settings(user.id, space_id).await?;
    if !plan::included(user.id, space_id, &settings)
        .await?
        .iter()
        .any(|account| account.id == transaction.account_id)
    {
        return Ok(nothing(Unavailable::AccountLeftOut));
    }

    let today = user.local_today();
    let history = History::of_space(user.id, space_id, today).await?;
    let links = &history.links;
    let key = concept.key();
    let concepts: Vec<(Uuid, String)> = history
        .older
        .iter()
        .chain(&history.transactions)
        .filter_map(|payment| Some((payment.id, Concept::of(payment)?.key())))
        .collect();
    // An older one is added, and that undone, through the last payment that shares its concept.
    let Some((linkable_id, _)) = concepts
        .iter()
        .filter(|(_, other)| *other == key)
        .max_by_key(|(id, _)| *id == transaction.id)
    else {
        return Ok(nothing(Unavailable::OutOfHistory));
    };
    let not_recurring = not_recurring_keys(user.id, space_id).await?;
    let mut charges = history.recent_charges(today);
    charges.retain(|charge| {
        charge.account_id == concept.account_id
            && charge.fingerprint.is_some()
            && charge.key != links.root_key(&key)
            // One listed apart from the charge it is linked to takes none.
            && links.root_key(&charge.key) == charge.key
            && !not_recurring.contains(&charge.key)
    });
    let rejections = Rejections::of_space(user.id, space_id).await?;
    let likely = recurring_matcher::likely_charge(&history, &rejections, &not_recurring, &key, today);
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
    // The link says where it is even when that charge isn't listed: undoing a new one brings it back.
    let listed = history.charges(today);
    let listed = |key: &str| listed.iter().find(|charge| charge.key == key);
    let current = match links.link_to_root(&key) {
        Some(link) => Some(json!({
            "key": link.charge_key,
            "name": listed(&link.charge_key).map_or(&link.charge_name, |charge| &charge.name),
            "linkId": links.link_of(&key).map(|link| link.id),
        })),
        None => listed(&key)
            .filter(|_| !not_recurring.contains(&key))
            .map(|charge| json!({ "key": charge.key, "name": charge.name, "linkId": null })),
    };

    Ok(json!({
        "unavailable": null,
        "concept": {
            "transactionId": linkable_id,
            "sourceText": source_text(transaction),
            // The ones that share its concept or are linked to it.
            "count": concepts.iter().filter(|(_, other)| *other == key || links.root_key(other) == key).count(),
            "charge": current,
        },
        "match": matched,
        "others": charges.iter().map(present_charge).collect::<Vec<_>>(),
    }))
}

fn nothing(reason: Unavailable) -> Value {
    json!({ "unavailable": reason, "concept": null, "match": null, "others": [] })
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
