//! `TransactionController::labels` with `ReplaceTransactionLabelsRequest` and
//! `TransactionLabeler::replace`: the labels of one of the caller's transactions.

use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use super::input::{ApiInput, Rule, Validator};
use super::transactions::{shown, with_resource_relations};
use super::{Owned, in_space, owned, sent_ids, space_of};
use crate::actions::transactions;
use crate::models::{Label, Transaction, TransactionPolicy, User};

/// Sets the transaction's labels to exactly those sent: an empty list clears them. An archived
/// label it doesn't carry yet is refused.
// @parity route:PUT /api/v1/transactions/{transaction}/labels
// @parity form-request:App\Http\Requests\Api\V1\ReplaceTransactionLabelsRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let transaction = owned(Transaction::query(), &user, &space, &id).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let found = Owned::Labels.found(&user, &space, input.get("label_ids")).await?;
    let in_space = in_space(&found, Owned::Labels.noun());
    Validator::new(&input)
        .field("label_ids", &[Rule::Present, Rule::Array, Rule::Max(100)])
        .items(
            "label_ids",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: true },
                Rule::Check(&in_space),
            ],
        )
        .refuse_unknown_fields()
        .finish()?;

    let label_ids = sent_ids(input.get("label_ids"));
    let carried = transaction.label_ids().await?;
    if let Some(label) = Label::first_newly_archived(&label_ids, &carried).await? {
        invalid!(label_ids => label.archived_message());
    }
    transactions::replace_labels(&transaction, label_ids).await?;

    let transaction = owned(with_resource_relations(Transaction::query()), &user, &space, &id).await?;

    Ok(Json(json!({ "data": shown(&transaction).await? })))
}
