//! `Api\V1\TransactionController` with `TransactionResource`, its form requests and
//! `App\Services\Transactions\TransactionSearch`: the caller's own transactions in a space. A
//! split original is soft-deleted, so only its parts are listed or found.

use laravel::db::{self, Condition};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::cursor::{self, Direction, Order};
use super::input::{self, ApiInput, Rule, Validator, int_value, lenient_day, php_string};
use super::{enum_value, ids_in_space, in_space, owned, sends_ids, space_of};
use crate::actions::transactions;
use crate::http::handlers::php_boolean;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Category, Label, Space, Transaction, TransactionPolicy, User, php_date};
use crate::space_resolver::owned_in_space;

/// The most recent day first.
const LATEST_FIRST: Order = &[("transaction_date", Direction::Desc), ("id", Direction::Desc)];

const SPLIT_PART_UNDELETABLE: &str = "This transaction is one part of a split, so deleting it on its own would leave the rest no longer adding up. Merge the split back first.";

/// The caller's transactions in the space matching the filters, the most recent day first.
///
/// Partial: see [`input::date`] for the dates it refuses that PHP takes.
// @parity route:GET /api/v1/transactions partial
// @parity form-request:App\Http\Requests\Api\V1\SearchTransactionsRequest partial
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = ApiInput::query(&request);
    let space = space_for_ids(&mut user, &input, &["account_id", "category_id", "label_ids"]).await?;
    let (accounts, categories, labels) = (
        field_ids(&user, space.as_ref(), &input, "account_id").await?,
        field_ids(&user, space.as_ref(), &input, "category_id").await?,
        field_ids(&user, space.as_ref(), &input, "label_ids").await?,
    );
    let (accounts, categories, labels) = (
        in_space(&accounts, "an account"),
        in_space(&categories, "a category"),
        in_space(&labels, "a label"),
    );

    Validator::new(&input)
        .field("query", &[Rule::Sometimes, Rule::String, Rule::Max(200)])
        .field("account_id", &[Rule::Sometimes, Rule::String, Rule::Check(&accounts)])
        .field(
            "category_id",
            &[Rule::Sometimes, Rule::String, Rule::Check(&categories)],
        )
        .field("label_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
        .items("label_ids", &[Rule::String, Rule::Check(&labels)])
        .field("from", &date_rules())
        .field("to", &date_rules())
        .field("min_amount", &[Rule::Sometimes, Rule::Integer])
        .field("max_amount", &[Rule::Sometimes, Rule::Integer])
        .finish()?;

    let space = match space {
        Some(space) => space,
        None => space_of(&mut user, &input).await?,
    };
    let query = Transaction::query()
        .filter(owned_in_space::<Transaction>(&user, &space) & Transaction::not_deleted() & search(&input));
    let (rows, has_more) = cursor::page(&request, "transactions", query, LATEST_FIRST).await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let rows = with_resource_relations(Transaction::query().filter(Transaction::id.is_in(ids.clone())))
        .get()
        .await?;
    let ordered: Vec<Value> = rows_in_order(&rows, &ids).map(resource).collect();

    Ok(cursor::answer(ordered, has_more))
}

// @parity route:GET /api/v1/transactions/{transaction}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let transaction = owned(with_resource_relations(Transaction::query()), &user, &space, &id).await?;

    Ok(Json(json!({ "data": resource(&transaction) })))
}

/// Deletes any transaction but one part of a split, a bank's or an import's included.
// @parity route:DELETE /api/v1/transactions/{transaction}
// @parity form-request:App\Http\Requests\Api\V1\DeleteTransactionRequest
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let transaction = owned(Transaction::query(), &user, &space, &id).await?;
    user.authorize(TransactionPolicy::delete, &transaction).await?;

    let mut validator = Validator::new(&input);
    validator.field("update_balance", &[Rule::Sometimes, Rule::Boolean]);
    let mut refusals = validator.unknown_field_refusals();
    if transaction.is_split_part() {
        refusals.insert("transaction".to_owned(), SPLIT_PART_UNDELETABLE.to_owned());
    }
    validator.add_refusals(refusals).finish()?;

    let id = transaction.id;
    let balance_updated =
        transactions::delete(transaction, input.get("update_balance").is_some_and(php_boolean)).await?;

    Ok(Json(
        json!({ "id": id, "deleted": true, "balance_updated": balance_updated }),
    ))
}

/// Sets the transaction's labels to exactly those sent: an empty list clears them. An archived
/// label it doesn't carry yet is refused.
// @parity route:PUT /api/v1/transactions/{transaction}/labels
// @parity form-request:App\Http\Requests\Api\V1\ReplaceTransactionLabelsRequest
pub async fn labels(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let transaction = owned(Transaction::query(), &user, &space, &id).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let found = field_ids(&user, Some(&space), &input, "label_ids").await?;
    let in_space = in_space(&found, "a label");
    Validator::new(&input)
        .field("label_ids", &[Rule::Present, Rule::Array, Rule::Max(100)])
        .items("label_ids", &[Rule::String, Rule::Distinct, Rule::Check(&in_space)])
        .refuse_unknown_fields()
        .finish()?;

    let label_ids = sent_uuids(input.get("label_ids"));
    ensure_assignable(&transaction, &label_ids).await?;
    transactions::replace_labels(&transaction, label_ids).await?;

    let transaction = owned(with_resource_relations(Transaction::query()), &user, &space, &id).await?;

    Ok(Json(json!({ "data": resource(&transaction) })))
}

/// `TransactionResource`.
pub(super) fn resource(transaction: &Transaction) -> Value {
    let account = transaction
        .account
        .try_loaded()
        .filter(|account| account.deleted_at.is_none());
    let category = transaction.category.try_loaded().and_then(Option::as_ref);
    let labels: Vec<Value> = transaction
        .labels
        .try_loaded()
        .into_iter()
        .flatten()
        .map(|label| json!({ "id": label.id, "name": label.name }))
        .collect();

    json!({
        "id": transaction.id,
        "space_id": transaction.space_id,
        "account": { "id": transaction.account_id, "name": account.map(|account| account.name.clone()) },
        "transaction_date": transaction.transaction_date.to_string(),
        "description": transaction.description,
        "amount": transaction.amount,
        "currency": transaction.currency_code,
        "category": category.map(|category| json!({ "id": category.id, "name": category.name })),
        "category_source": transaction.category_source.map(enum_value),
        "labels": labels,
        "source": enum_value(transaction.source),
        "creditor_name": transaction.creditor_name,
        "debtor_name": transaction.debtor_name,
        "notes": transaction.notes,
        "split_parent_id": transaction.split_parent_id,
        "created_at": transaction.created_at.map(php_date::iso8601),
    })
}

/// The relations [`resource`] reads (`TransactionResource::Relations`).
pub(super) fn with_resource_relations(query: laravel::db::Builder<Transaction>) -> laravel::db::Builder<Transaction> {
    query.with((Transaction::account, Transaction::category, Transaction::labels))
}

fn rows_in_order<'a>(rows: &'a [Transaction], ids: &'a [Uuid]) -> impl Iterator<Item = &'a Transaction> {
    ids.iter().filter_map(|id| rows.iter().find(|row| row.id == *id))
}

fn date_rules() -> [Rule<'static>; 3] {
    [
        Rule::Sometimes,
        Rule::Check(&input::date),
        Rule::Check(&input::storable_date),
    ]
}

/// `TransactionSearch::query`'s filters, already validated.
fn search(input: &ApiInput) -> Condition {
    let text = |field: &str| input.get(field).map(php_string).filter(|text| !text.is_empty());
    let day = |field: &str| input.get(field).and_then(lenient_day);
    let term = text("query").map(|term| format!("%{term}%"));
    let label_ids = sent_uuids(input.get("label_ids"));

    db::all(
        [
            term.map(|term| {
                Transaction::description.like(term.clone())
                    | Transaction::creditor_name.like(term.clone())
                    | Transaction::debtor_name.like(term)
            }),
            text("account_id").map(|id| db::col("transactions.account_id").eq(id)),
            text("category_id").map(|id| db::col("transactions.category_id").eq(id)),
            (!label_ids.is_empty()).then(|| Transaction::labels.exists_where(Label::id.is_in(label_ids))),
            Some(Transaction::transaction_date_within(day("from"), day("to"))),
            input
                .get("min_amount")
                .map(|amount| Transaction::amount.ge(int_value(amount))),
            input
                .get("max_amount")
                .map(|amount| Transaction::amount.le(int_value(amount))),
        ]
        .into_iter()
        .flatten(),
    )
}

/// The space, resolved before validating when a field sends an id to look up there, as
/// `ChecksIdsInSpace` resolves it inside its rule: a bad `space` then answers alone.
async fn space_for_ids(user: &mut User, input: &ApiInput, fields: &[&str]) -> laravel::Result<Option<Space>> {
    if !fields.iter().any(|field| sends_ids(input.get(field))) {
        return Ok(None);
    }

    Ok(Some(space_of(user, input).await?))
}

/// The ids among `field`'s value that name the caller's own rows of its kind in the space.
async fn field_ids(user: &User, space: Option<&Space>, input: &ApiInput, field: &str) -> laravel::Result<Vec<String>> {
    let (Some(space), Some(value)) = (space, input.get(field)) else {
        return Ok(Vec::new());
    };
    let values = [value];

    match field {
        "account_id" => ids_in_space(Account::query(), Account::id, user, space, &values).await,
        "category_id" => ids_in_space(Category::query(), Category::id, user, space, &values).await,
        _ => ids_in_space(Label::query(), Label::id, user, space, &values).await,
    }
}

/// The ids a validated list of ids holds.
fn sent_uuids(value: Option<&Value>) -> Vec<Uuid> {
    let items: Vec<&Value> = match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(items)) => items.values().collect(),
        _ => Vec::new(),
    };

    items
        .into_iter()
        .filter_map(|item| item.as_str().and_then(crate::rules::laravel_uuid))
        .collect()
}

/// `ArchivedLabelGuard::ensureAssignable`: an archived label the transaction doesn't carry yet is
/// refused under `label_ids`.
async fn ensure_assignable(transaction: &Transaction, label_ids: &[Uuid]) -> laravel::Result<()> {
    let carried = transaction.label_ids().await?;
    let added: Vec<Uuid> = label_ids.iter().copied().filter(|id| !carried.contains(id)).collect();
    if added.is_empty() {
        return Ok(());
    }

    let archived = Label::query()
        .filter(Label::id.is_in(added) & Label::archived() & Label::not_deleted())
        .first()
        .await?;
    if let Some(label) = archived {
        laravel::validation::invalid!(label_ids => label.archived_message());
    }

    Ok(())
}
