//! `TransactionController::split` and `mergeSplits` with `SplitTransactionRequest` and
//! `MergeTransactionSplitsRequest`: the split of one of the caller's transactions as a
//! sub-resource. `store` splits it into parts, each with its own amount, category and labels;
//! `destroy` (`POST …/merge-splits`) merges them back from any part.

use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::input::{ApiInput, Rule, Validator, int_value};
use super::transactions::{shown_all, shown_parts};
use super::{Owned, in_space, owned, sent_ids, space_of};
use crate::models::{Transaction, TransactionPolicy, User};
use crate::rules::laravel_uuid;
use crate::services::transaction_splitter::{self, MAX_PARTS, Part};

/// Replaces the transaction with its parts, which must add up to it and move money the same way.
// @parity route:POST /api/v1/transactions/{transaction}/split
// @parity form-request:App\Http\Requests\Api\V1\SplitTransactionRequest
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let transaction = owned(Transaction::query(), &user, &space, &id).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let categories = Owned::Categories
        .found(&user, &space, Some(&input.reached("splits.*.category_id")))
        .await?;
    let labels = Owned::Labels
        .found(&user, &space, Some(&input.reached("splits.*.label_ids.*")))
        .await?;
    let (categories, labels) = (
        in_space(&categories, Owned::Categories.noun()),
        in_space(&labels, Owned::Labels.noun()),
    );

    let mut validator = Validator::new(&input);
    part_rules(&mut validator, &categories, &labels);
    let mut refusals = validator.unknown_field_refusals();
    if transaction.is_split_part() {
        refusals.insert(
            "transaction".to_owned(),
            transaction_splitter::SPLIT_PART_UNSPLITTABLE.to_owned(),
        );
    }
    validator.add_refusals(refusals);
    let parts = sent_parts(&input);
    if validator.passes()
        && let Some(error) = transaction_splitter::parts_error(&transaction, &parts)
    {
        validator.add("splits", error);
    }
    validator.finish()?;

    let created = transaction_splitter::split(&transaction, &parts).await?;
    let ids: Vec<Uuid> = created.iter().map(|part| part.id).collect();

    Ok((StatusCode::CREATED, Json(json!({ "data": shown_parts(&ids).await? }))).into_response())
}

/// Puts the original back, from any one of its parts, and answers with it.
// @parity route:POST /api/v1/transactions/{transaction}/merge-splits
// @parity form-request:App\Http\Requests\Api\V1\MergeTransactionSplitsRequest
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let transaction = owned(Transaction::query(), &user, &space, &id).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let mut validator = Validator::new(&input);
    let mut refusals = validator.unknown_field_refusals();
    if let Some(error) = transaction_splitter::merge_error(&transaction).await? {
        refusals.insert("transaction".to_owned(), error.to_owned());
    }
    validator.add_refusals(refusals).finish()?;

    let original = transaction_splitter::merge(&transaction).await?;
    let shown = shown_all(&[original.id]).await?.into_iter().next().or_abort(404)?;

    Ok(Json(json!({ "data": shown })))
}

/// `TransactionSplitter::partRules`, with what else is asked of each category and label.
pub(crate) fn part_rules(
    validator: &mut Validator<'_>,
    categories: &dyn Fn(&Value) -> Option<String>,
    labels: &dyn Fn(&Value) -> Option<String>,
) {
    validator
        .field(
            "splits",
            &[Rule::Required, Rule::Array, Rule::Min(2), Rule::Max(MAX_PARTS as i64)],
        )
        .wildcard("splits.*.amount", &[Rule::Required, Rule::Integer])
        .wildcard(
            "splits.*.category_id",
            &[Rule::Nullable, Rule::String, Rule::Check(categories)],
        )
        .wildcard("splits.*.label_ids", &[Rule::Nullable, Rule::Array, Rule::Max(100)])
        .wildcard(
            "splits.*.label_ids.*",
            &[
                Rule::Required,
                Rule::String,
                Rule::Distinct { ignore_case: true },
                Rule::Check(labels),
            ],
        );
}

/// The category a part names. Empty text or "0", which only an MCP tool lets through, names none that
/// exists: writing the part fails, as PHP's does.
fn category_id(sent: &str) -> Uuid {
    laravel_uuid(sent).unwrap_or_else(Uuid::nil)
}

/// `SplitTransactionRequest::splits`: the parts sent, read once they passed the rules.
pub(crate) fn sent_parts(input: &ApiInput) -> Vec<Part> {
    let parts: Vec<&Value> = match input.get("splits") {
        Some(Value::Array(parts)) => parts.iter().collect(),
        Some(Value::Object(parts)) => parts.values().collect(),
        _ => Vec::new(),
    };

    parts
        .into_iter()
        .map(|part| Part {
            amount: part.get("amount").map(int_value).unwrap_or_default(),
            category_id: part.get("category_id").and_then(Value::as_str).map(category_id),
            label_ids: sent_ids(part.get("label_ids")),
        })
        .collect()
}
