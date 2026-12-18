//! `RecurringChargeKindClassifier`: asks TypeSafe AI's Jev whether each recurring charge of a space
//! is a subscription or a fixed cost, one request per charge nobody classified yet, sent
//! concurrently. Jev sees the charge's name, amount, frequency and category, never the transactions
//! behind it.
//!
//! An answer is stored as the AI's; one below `ai_categorization.recurring_kind_confidence`, or
//! "unsure", is stored with no kind, so the charge is not sent again and waits for the user. A
//! request that fails stores nothing, so the next visit tries it again. The user's own choice is
//! never overwritten.

use std::collections::{HashMap, HashSet};

use laravel::http::client::Response;
use laravel::model::create;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::jev;
use crate::config::ai::AiCategorization;
use crate::enums::{RecurringChargeKind, RecurringChargeKindSource};
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Category, ForecastRecurringKind, User};
use crate::services::forecast::recurring::{self, RecurringCharge};
use crate::support::{money, php_value};

/// `classify()`: asks about the space's charges nobody classified yet and stores the answers; how
/// many it classified.
///
/// # Errors
///
/// Fails when the charges, the kinds or the categories can't be read, or an answer stored.
pub async fn classify(user: &User, space_id: Uuid) -> laravel::Result<usize> {
    let classified: HashSet<String> = ForecastRecurringKind::query()
        .filter(ForecastRecurringKind::user_id.eq(user.id) & ForecastRecurringKind::for_space(space_id))
        .pluck(ForecastRecurringKind::charge_key)
        .await?
        .into_iter()
        .collect();
    let pending: Vec<RecurringCharge> = recurring::for_user(user.id, space_id, user.local_today())
        .await?
        .into_iter()
        .filter(|charge| !classified.contains(&charge.key))
        .collect();
    if pending.is_empty() {
        return Ok(0);
    }

    let categories = category_names(&pending).await?;
    let bodies = pending
        .iter()
        .map(|charge| {
            body(
                charge,
                charge
                    .category_id
                    .and_then(|id| categories.get(&id))
                    .map(String::as_str),
            )
        })
        .collect();
    let responses = jev::pool(bodies).await;
    let threshold = AiCategorization::recurring_kind_confidence().await?;

    let mut count = 0;
    for (charge, sent) in pending.iter().zip(responses) {
        let response = match sent {
            Ok(response) if !response.failed() => response,
            failed => {
                if !jev::is_transient(&failed)
                    && let Err(error) = failed.and_then(Response::ensure_successful)
                {
                    laravel::report(error);
                }
                continue;
            }
        };

        let kind = kind_of(&response, threshold);
        ForecastRecurringKind::first_or_create(
            ForecastRecurringKind::user_id.eq(user.id)
                & ForecastRecurringKind::space_id.eq(space_id)
                & ForecastRecurringKind::charge_key.eq(charge.key.as_str()),
            create!(ForecastRecurringKind {
                kind: kind,
                source: RecurringChargeKindSource::Ai,
                ..
            }),
        )
        .await?;
        count += usize::from(kind.is_some());
    }

    Ok(count)
}

/// Each charge's category as "Parent › Child", by id.
async fn category_names(charges: &[RecurringCharge]) -> laravel::Result<HashMap<Uuid, String>> {
    let ids: Vec<Uuid> = charges
        .iter()
        .filter_map(|charge| charge.category_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let categories = Category::query()
        .filter(Category::id.is_in(ids) & Category::not_deleted())
        .get()
        .await?;
    let parent_ids: Vec<Uuid> = categories.iter().filter_map(|category| category.parent_id).collect();
    let parents: HashMap<Uuid, String> = Category::query()
        .filter(Category::id.is_in(parent_ids) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|parent| (parent.id, parent.name))
        .collect();

    Ok(categories
        .into_iter()
        .map(|category| {
            let name = match category.parent_id.and_then(|id| parents.get(&id)) {
                Some(parent) => format!("{parent} › {}", category.name),
                None => category.name,
            };

            (category.id, name)
        })
        .collect())
}

fn body(charge: &RecurringCharge, category: Option<&str>) -> Value {
    json!({
        "model": jev::model(),
        "state": {
            "text": charge.name,
            "amount": money::to_major(charge.amount, &charge.currency_code),
            "currency": charge.currency_code,
            "frequency": charge.frequency,
            "category": category,
        },
        "questions": {
            "kind": {
                "type": "choice",
                "instructions": "This charge repeats in the bank account of a personal-finance app user. Is it a subscription or a fixed cost? Choose \"unsure\" if it cannot be told; do not guess.",
                "criteria": {
                    "subscription": "A subscription: a service or membership the user signed up for and could cancel at will (streaming, music, software, apps, cloud storage, newspapers, gyms, clubs, boxes, donations).",
                    "fixed": "A fixed cost: an obligation or essential bill the user lives with (rent, mortgage, loan or card repayments, insurance, utilities such as water, power or gas, phone and internet, taxes, school fees, community or condo fees).",
                    "unsure": "Cannot be told from the charge",
                },
            },
        },
    })
}

/// The kind Jev gave, `None` when it's unsure or not sure enough.
fn kind_of(response: &Response, threshold: f64) -> Option<RecurringChargeKind> {
    let answer = response
        .json::<Value>()
        .ok()
        .and_then(|body| body.get("answers").and_then(|answers| answers.get("kind")).cloned())
        .unwrap_or(Value::Null);
    let confidence = answer.get("confidence").map_or(0.0, php_value::float);
    if confidence < threshold {
        return None;
    }

    match answer.get("choice").and_then(Value::as_str) {
        Some("subscription") => Some(RecurringChargeKind::Subscription),
        Some("fixed") => Some(RecurringChargeKind::Fixed),
        _ => None,
    }
}
