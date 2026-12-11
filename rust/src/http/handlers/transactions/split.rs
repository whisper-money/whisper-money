//! `App\Http\Controllers\TransactionSplitController`: splitting a transaction into parts, and
//! putting it back together, through [`transaction_splitter`].

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, ValidatesRequest};
use serde_json::{Value, json};

use super::owned_ids;
use super::writes::with_labels;
use crate::models::{Transaction, TransactionPolicy, User};
use crate::services::transaction_splitter::{self, Part};

/// One part of `SplitTransactionRequest`.
#[laravel::input]
pub struct SplitPart {
    #[validate(required)]
    amount: i64,
    /// Text, so an id that isn't a UUID fails the ownership check with PHP's message.
    category_id: Option<String>,
    #[validate(each(required, uuid))]
    label_ids: Option<Vec<String>>,
}

/// `SplitTransactionRequest`: shape and ownership only; whether the parts divide the original is
/// the splitter's to say.
// @parity form-request:App\Http\Requests\SplitTransactionRequest
#[laravel::input]
pub struct SplitTransaction {
    #[validate(required, min_items(2), max_items(20))]
    splits: Vec<SplitPart>,
}

impl ValidatesRequest for SplitTransaction {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

/// Replaces a transaction with the parts asked for. A part keeps everything of the original but
/// its amount, category and labels.
// @parity route:POST /transactions/{transaction}/split
pub async fn store(
    Authenticated(user): Authenticated<User>,
    transaction: Transaction,
    Valid(form): Valid<SplitTransaction>,
) -> laravel::Result<Response> {
    let parts = owned_parts(&user, form.splits).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let created = transaction_splitter::split(&transaction, &parts).await?;
    let data = created
        .into_iter()
        .map(|part| {
            let mut part = serde_json::to_value(part)?;
            if let Some(fields) = part.as_object_mut() {
                // Left out of PHP's `replicate()`, so absent from the model it answers with.
                for key in ["ai_confidence", "ai_suggested_category_id", "ai_suggested_category_at"] {
                    fields.remove(key);
                }
            }
            Ok(part)
        })
        .collect::<laravel::Result<Vec<Value>>>()?;

    Ok((StatusCode::CREATED, Json(json!({ "data": data }))).into_response())
}

/// Merges the split one of whose parts this is back into its original.
// @parity route:DELETE /transactions/{transaction}/split
pub async fn destroy(Authenticated(user): Authenticated<User>, transaction: Transaction) -> laravel::Result<Response> {
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let original = transaction_splitter::merge(&transaction).await?;

    Ok(Json(json!({ "data": with_labels(original.id).await? })).into_response())
}

/// The parts, once their categories and labels are known to be the user's (`exists`, deleted rows
/// included), each refused under its own key with Laravel's default message.
async fn owned_parts(user: &User, splits: Vec<SplitPart>) -> laravel::Result<Vec<Part>> {
    let mut errors = InvalidInput::new();
    let category_ids: Vec<Uuid> = splits
        .iter()
        .filter_map(|part| part.category_id.as_deref()?.parse().ok())
        .collect();
    let categories = owned_ids("categories", user, &category_ids).await?;
    let label_ids: Vec<Uuid> = splits
        .iter()
        .flat_map(|part| part.label_ids.iter().flatten())
        .filter_map(|id| id.parse().ok())
        .collect();
    let labels = owned_ids("labels", user, &label_ids).await?;

    let mut parts = Vec::with_capacity(splits.len());
    for (index, split) in splits.into_iter().enumerate() {
        let category_id = split.category_id.as_deref().and_then(|id| id.parse::<Uuid>().ok());
        if split.category_id.is_some() && !category_id.is_some_and(|id| categories.contains(&id)) {
            let field = format!("splits.{index}.category_id");
            errors.add(field.clone(), format!("The selected {field} is invalid."));
        }
        let mut part_labels = Vec::new();
        for (position, id) in split.label_ids.iter().flatten().enumerate() {
            match id.parse::<Uuid>().ok().filter(|id| labels.contains(id)) {
                Some(id) => part_labels.push(id),
                None => {
                    let field = format!("splits.{index}.label_ids.{position}");
                    errors.add(field.clone(), format!("The selected {field} is invalid."));
                }
            }
        }
        parts.push(Part {
            amount: split.amount,
            category_id,
            label_ids: part_labels,
        });
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    Ok(parts)
}
