//! `Api\V1\TransactionController` with `TransactionResource`, its form requests and
//! `App\Services\Transactions\TransactionSearch`: the caller's own transactions in a space. A
//! split original is soft-deleted, so only its parts are listed or found. Their labels are
//! [`super::transaction_labels`].

use laravel::db::{self, Condition, FromRow};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::cursor::{self, Direction, Order};
use laravel::validation::{Sometimes, invalid};

use super::input::{self, ApiInput, Rule, Validator, cast_to_string, filled_text, int_value};
use super::{Owned, enum_value, found_in_space, in_space, owned, sent_ids, space_for_lookups, space_of};
use crate::actions::transactions::{self, EditedDay, NewTransaction, TransactionChanges};
use crate::currencies;
use crate::enums::TransactionSource;
use crate::http::handlers::boolean_input;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Label, Space, Transaction, TransactionPolicy, User, model_date};
use crate::rules::laravel_uuid;
use crate::space_resolver::owned_in_space;
use crate::support::{date_parsing, mysql_date};

/// The most recent day first.
const LATEST_FIRST: Order = &[("transaction_date", Direction::Desc), ("id", Direction::Desc)];

pub(crate) const SPLIT_PART_UNDELETABLE: &str = "This transaction is one part of a split, so deleting it on its own would leave the rest no longer adding up. Merge the split back first.";

/// The caller's transactions in the space matching the filters, the most recent day first.
// @parity route:GET /api/v1/transactions
// @parity form-request:App\Http\Requests\Api\V1\SearchTransactionsRequest
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = ApiInput::query(&request);
    let space = space_for_lookups(&LOOKUPS, &mut user, &input).await?;
    let [accounts, categories, labels] = found_in_space(&LOOKUPS, &user, space.as_ref(), &input).await?;
    let [accounts, categories, labels] = [
        in_space(&accounts, Owned::Accounts.noun()),
        in_space(&categories, Owned::Categories.noun()),
        in_space(&labels, Owned::Labels.noun()),
    ];

    Validator::new(&input)
        .field("query", &[Rule::Sometimes, Rule::String, Rule::Max(200)])
        .field("account_id", &[Rule::Sometimes, Rule::String, Rule::Check(&accounts)])
        .field(
            "category_id",
            &[Rule::Sometimes, Rule::String, Rule::Check(&categories)],
        )
        .field("label_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
        .field("from", &date_rules())
        .field("to", &date_rules())
        .field("min_amount", &[Rule::Sometimes, Rule::Integer])
        .field("max_amount", &[Rule::Sometimes, Rule::Integer])
        .items("label_ids", &[Rule::String, Rule::Check(&labels)])
        .finish()?;

    let space = match space {
        Some(space) => space,
        None => space_of(&mut user, &input).await?,
    };
    let query = Transaction::query()
        .filter(owned_in_space::<Transaction>(&user, &space) & Transaction::not_deleted() & search(&input));
    let (rows, has_more) = cursor::page(&request, "transactions", query, LATEST_FIRST).await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();

    Ok(cursor::answer(shown_all(&ids).await?, has_more))
}

/// Records a transaction by hand in one of the caller's accounts of the space, applying it to the
/// account's balance when asked.
// @parity route:POST /api/v1/transactions
// @parity form-request:App\Http\Requests\Api\V1\StoreTransactionRequest
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_for_lookups(&LOOKUPS, &mut user, &input).await?;
    let [accounts, categories, labels] = found_in_space(&LOOKUPS, &user, space.as_ref(), &input).await?;
    let [accounts, categories, labels] = [
        in_space(&accounts, Owned::Accounts.noun()),
        in_space(&categories, Owned::Categories.noun()),
        in_space(&labels, Owned::Labels.noun()),
    ];
    let codes: Vec<&str> = currencies::account_codes().collect();

    let mut validator = Validator::new(&input);
    validator.field("account_id", &[Rule::Required, Rule::String, Rule::Check(&accounts)]);
    field_rules(&mut validator, &codes, &categories, true);
    validator
        .field("label_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
        .items(
            "label_ids",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: false },
                Rule::Check(&labels),
            ],
        )
        .refuse_unknown_fields()
        .finish()?;

    let space = match space {
        Some(space) => space,
        None => space_of(&mut user, &input).await?,
    };
    let account = owned(
        Account::query(),
        &user,
        &space,
        &input.get("account_id").map(cast_to_string).unwrap_or_default(),
    )
    .await?;

    let Recorded {
        id,
        day,
        balance_updated,
    } = record(&user, &space, &account, &input).await?;

    let Json(mut answer) = written(id, balance_updated).await?;
    answer["data"]["transaction_date"] = json!(day);

    Ok((StatusCode::CREATED, Json(answer)).into_response())
}

/// A transaction just recorded.
pub(crate) struct Recorded {
    pub id: Uuid,
    /// The day the model answers with, which it holds as sent: it isn't read back from the row.
    pub day: String,
    pub balance_updated: bool,
}

/// Records the validated input in the account, unless one of its labels is archived.
///
/// # Errors
///
/// Fails on an archived label, on a date the database can't store, or when a row can't be written.
pub(crate) async fn record(
    user: &User,
    space: &Space,
    account: &Account,
    input: &ApiInput,
) -> laravel::Result<Recorded> {
    let label_ids = sent_ids(input.get("label_ids"));
    if let Some(label) = Label::first_newly_archived(&label_ids, &[]).await? {
        invalid!(label_ids => label.archived_message());
    }

    let sent_date = input.get("transaction_date").map(cast_to_string).unwrap_or_default();
    let (held, stored_date) = created_day(&sent_date)?;
    let update_balance = balance_asked(input);
    // A day past what MySQL holds can't move a balance: PHP's adjuster fails on it.
    let transaction_date = match held.date() {
        Some(day) => day,
        None if update_balance => laravel::abort!(500),
        None => stored_date,
    };
    let fields = NewTransaction {
        description: input.get("description").map(cast_to_string).unwrap_or_default(),
        transaction_date,
        stored_date: Some(stored_date),
        amount: input.get("amount").map(int_value).unwrap_or_default(),
        currency_code: filled_text(input.get("currency_code")),
        category_id: filled_text(input.get("category_id")).and_then(|id| laravel_uuid(&id)),
        notes: filled_text(input.get("notes")),
        creditor_name: filled_text(input.get("creditor_name")),
        debtor_name: filled_text(input.get("debtor_name")),
    };
    let (transaction, balance_updated) =
        transactions::create(user, space, account, fields, label_ids, update_balance).await?;

    Ok(Recorded {
        id: transaction.id,
        day: held.date_string(),
        balance_updated,
    })
}

// @parity route:GET /api/v1/transactions/{transaction}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let transaction = owned(with_resource_relations(Transaction::query()), &user, &space, &id).await?;

    Ok(Json(json!({ "data": shown(&transaction).await? })))
}

/// Edits a transaction. A bank's or an import's keeps the fields that came from there, all but its
/// day, and a part of a split all of them: the original holds those.
// @parity route:PATCH /api/v1/transactions/{transaction}
// @parity form-request:App\Http\Requests\Api\V1\UpdateTransactionRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let transaction = owned(Transaction::query(), &user, &space, &id).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let accounts = Owned::Accounts.found(&user, &space, input.get("account_id")).await?;
    let categories = Owned::Categories.found(&user, &space, input.get("category_id")).await?;
    let (accounts, categories) = (
        in_space(&accounts, Owned::Accounts.noun()),
        in_space(&categories, Owned::Categories.noun()),
    );
    let codes: Vec<&str> = currencies::account_codes().collect();

    let mut validator = Validator::new(&input);
    validator.field("account_id", &[Rule::Sometimes, Rule::String, Rule::Check(&accounts)]);
    field_rules(&mut validator, &codes, &categories, false);
    let mut refusals = validator.unknown_field_refusals();
    let locked = locked_core_fields(&transaction, &input);
    if let Some(error) = locked_core_field_error(&transaction, &locked, "") {
        for field in locked {
            refusals.insert(field.to_owned(), error.clone());
        }
    }
    validator.add_refusals(refusals).finish()?;

    let (transaction, balance_updated) =
        transactions::update(transaction, changes(&input)?, balance_asked(&input)).await?;

    written(transaction.id, balance_updated).await
}

/// What the validated input of an edit changes.
///
/// # Errors
///
/// Fails on a date the database can't store.
pub(crate) fn changes(input: &ApiInput) -> laravel::Result<TransactionChanges> {
    Ok(TransactionChanges {
        description: input.get("description").map(cast_to_string),
        amount: input.get("amount").map(int_value),
        transaction_date: input.get("transaction_date").map(edited_day).transpose()?,
        currency_code: input.get("currency_code").map(cast_to_string),
        account_id: input.get("account_id").and_then(input::uuid_value),
        notes: optional_text(input, "notes"),
        creditor_name: optional_text(input, "creditor_name"),
        debtor_name: optional_text(input, "debtor_name"),
        category_id: match input.get("category_id") {
            Some(value) => Sometimes::Present(filled_text(Some(value)).and_then(|id| laravel_uuid(&id))),
            None => Sometimes::Missing,
        },
    })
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
        transactions::delete(transaction, input.get("update_balance").is_some_and(boolean_input)).await?;

    Ok(Json(
        json!({ "id": id, "deleted": true, "balance_updated": balance_updated }),
    ))
}

/// One label a transaction carries, as `TransactionResource` shows it.
#[derive(FromRow)]
pub(crate) struct CarriedLabel {
    id: Uuid,
    name: String,
    pivot_transaction_id: Uuid,
    #[expect(dead_code, reason = "selected so the query, and its plan, is PHP's")]
    pivot_label_id: Uuid,
}

/// Which columns of a label PHP reads, which decides the plan MySQL picks and so the order the
/// labels come back in.
#[derive(Clone, Copy)]
pub(crate) enum LabelColumns {
    /// The eager load of `labels:id,name`, for a list or a single transaction.
    Shown,
    /// `$transaction->load('labels')`, every column, as a split loads each part's labels.
    Every,
}

/// The live labels of these transactions, read with the very query PHP runs for them, the
/// pivot's timestamps included (`withTimestamps`). PHP shows them in the order the database hands
/// them back, which follows the plan MySQL picks for that query: the same columns keep the same
/// plan, so don't trim them or add an order.
///
/// # Errors
///
/// Fails when the labels can't be read.
pub(crate) async fn carried_labels(ids: &[Uuid], columns: LabelColumns) -> laravel::Result<Vec<CarriedLabel>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let label = match columns {
        LabelColumns::Shown => db::raw!("labels.id as `id`, labels.name as `name`"),
        LabelColumns::Every => db::raw!("labels.*"),
    };

    db::table("labels")
        .join(
            "label_transaction",
            db::col("labels.id").eq(db::col("label_transaction.label_id")),
        )
        .filter(
            db::col("label_transaction.transaction_id").is_in(ids.to_vec()) & db::col("labels.deleted_at").is_null(),
        )
        .select((
            label,
            db::raw!("label_transaction.transaction_id").alias("pivot_transaction_id"),
            db::raw!("label_transaction.label_id").alias("pivot_label_id"),
            db::raw!("label_transaction.created_at").alias("pivot_created_at"),
            db::raw!("label_transaction.updated_at").alias("pivot_updated_at"),
        ))
        .get::<CarriedLabel>()
        .await
}

/// The transaction's own labels among those read, as every row shows them.
pub(crate) fn labels_of(transaction: &Transaction, carried: &[CarriedLabel]) -> Vec<Value> {
    carried
        .iter()
        .filter(|label| label.pivot_transaction_id == transaction.id)
        .map(|label| json!({ "id": label.id, "name": label.name }))
        .collect()
}

/// `TransactionResource`, with the labels [`carried_labels`] read.
// @parity api-resource:App\Http\Resources\V1\TransactionResource
fn resource(transaction: &Transaction, carried: &[CarriedLabel]) -> Value {
    let account = transaction
        .account
        .try_loaded()
        .filter(|account| account.deleted_at.is_none());
    let category = transaction.category.try_loaded().and_then(Option::as_ref);
    json!({
        "id": transaction.id,
        "space_id": transaction.space_id,
        "account": { "id": transaction.account_id, "name": account.map(|account| account.name.clone()) },
        "transaction_date": transaction.transaction_date.to_string(),
        "description": transaction.description,
        "source_description": transaction.source_text(),
        "amount": transaction.amount,
        "currency": transaction.currency_code,
        "category": category.map(|category| json!({ "id": category.id, "name": category.name })),
        "category_source": transaction.category_source.map(enum_value),
        "labels": labels_of(transaction, carried),
        "source": enum_value(transaction.source),
        "creditor_name": transaction.creditor_name,
        "debtor_name": transaction.debtor_name,
        "notes": transaction.notes,
        "split_parent_id": transaction.split_parent_id,
        "created_at": transaction.created_at.map(model_date::iso8601),
    })
}

/// The relations [`resource`] reads besides the labels (`TransactionResource::Relations`).
pub(crate) fn with_resource_relations(query: laravel::db::Builder<Transaction>) -> laravel::db::Builder<Transaction> {
    query.with((Transaction::account, Transaction::category))
}

/// These rows, in this order, as [`resource`] shows them.
pub(super) async fn shown_all(ids: &[Uuid]) -> laravel::Result<Vec<Value>> {
    let rows = with_resource_relations(Transaction::query().filter(Transaction::id.is_in(ids.to_vec())))
        .get()
        .await?;
    let carried = carried_labels(ids, LabelColumns::Shown).await?;

    Ok(rows_in_order(&rows, ids).map(|row| resource(row, &carried)).collect())
}

/// The parts of a split as PHP answers them: each part's labels loaded on their own
/// (`$created->load('labels')`), every column of the label read.
pub(super) async fn shown_parts(ids: &[Uuid]) -> laravel::Result<Vec<Value>> {
    let rows = with_resource_relations(Transaction::query().filter(Transaction::id.is_in(ids.to_vec())))
        .get()
        .await?;
    let mut shown = Vec::with_capacity(ids.len());
    for row in rows_in_order(&rows, ids) {
        shown.push(resource(row, &carried_labels(&[row.id], LabelColumns::Every).await?));
    }

    Ok(shown)
}

/// One transaction as [`resource`] shows it.
pub(super) async fn shown(transaction: &Transaction) -> laravel::Result<Value> {
    Ok(resource(
        transaction,
        &carried_labels(&[transaction.id], LabelColumns::Shown).await?,
    ))
}

pub(crate) fn rows_in_order<'a>(rows: &'a [Transaction], ids: &'a [Uuid]) -> impl Iterator<Item = &'a Transaction> {
    ids.iter().filter_map(|id| rows.iter().find(|row| row.id == *id))
}

pub(crate) fn date_rules() -> [Rule<'static>; 3] {
    [
        Rule::Sometimes,
        Rule::Check(&input::date),
        Rule::Check(&input::storable_date),
    ]
}

/// `TransactionSearch::query`'s filters, already validated.
pub(crate) fn search(input: &ApiInput) -> Condition {
    let text = |field: &str| input.get(field).map(cast_to_string).filter(|text| !text.is_empty());
    // `Transaction::dateBound`: the day `Carbon::parse` reads, compared by MySQL as a string. One
    // MySQL doesn't read as a date (a year past 9999) matches no row: MySQL warns and the
    // comparison is false, as it is the first time a prepared statement runs with it (`None`).
    let bound = |field: &str| {
        text(field).filter(|sent| !sent.trim().is_empty()).map(|sent| {
            let day = date_parsing::carbon_parse(&sent, laravel::now().timestamp())
                .map_or(sent, |moment| moment.date_string());
            mysql_date::stored(&day).is_some().then_some(day)
        })
    };
    let term = text("query").map(|term| format!("%{term}%"));
    let label_ids = sent_ids(input.get("label_ids"));

    db::all(
        [
            term.map(|term| {
                Transaction::description.like(term.clone())
                    | Transaction::source_description.like(term.clone())
                    | Transaction::creditor_name.like(term.clone())
                    | Transaction::debtor_name.like(term)
            }),
            text("account_id").map(|id| db::col("transactions.account_id").eq(id)),
            text("category_id").map(|id| db::col("transactions.category_id").eq(id)),
            (!label_ids.is_empty()).then(|| Transaction::labels.exists_where(Label::id.is_in(label_ids))),
            bound("from").map(|from| match from {
                Some(day) => db::col("transactions.transaction_date").ge(day),
                None => no_row(),
            }),
            bound("to").map(|to| match to {
                Some(day) => db::col("transactions.transaction_date").le(day),
                None => no_row(),
            }),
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

/// A condition no row meets.
fn no_row() -> Condition {
    db::col("transactions.id").is_null()
}

/// The fields a search narrows by row, looked up in the space as `ChecksIdsInSpace` does.
const LOOKUPS: [(&str, Owned); 3] = [
    ("account_id", Owned::Accounts),
    ("category_id", Owned::Categories),
    ("label_ids", Owned::Labels),
];

/// The rules `ValidatesTransactionWrites::transactionFields` gives every field but `account_id`,
/// of a create (`required` ones) or an edit (`sometimes`).
fn field_rules<'a>(
    validator: &mut Validator<'a>,
    codes: &[&str],
    categories: &dyn Fn(&Value) -> Option<String>,
    creating: bool,
) {
    core_field_rules(validator, codes, creating);
    validator
        .field(
            "category_id",
            &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Check(categories)],
        )
        .field(
            "creditor_name",
            &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(255)],
        )
        .field(
            "debtor_name",
            &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(255)],
        )
        .field(
            "notes",
            &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(10_000)],
        )
        .field("update_balance", &[Rule::Sometimes, Rule::Boolean]);
}

/// The first of [`field_rules`], which the MCP tools share.
pub(crate) fn core_field_rules(validator: &mut Validator<'_>, codes: &[&str], creating: bool) {
    let presence = || if creating { Rule::Required } else { Rule::Sometimes };
    validator
        .field("description", &[presence(), Rule::String, Rule::Max(1000)])
        .field("amount", &[presence(), Rule::Integer])
        .field(
            "transaction_date",
            &[
                presence(),
                Rule::Check(&input::date),
                Rule::Check(&input::storable_date),
            ],
        )
        .field("currency_code", &[Rule::Sometimes, Rule::String, Rule::OneOf(codes)]);
}

/// The fields a bank's or an import's transaction keeps from there, in this order.
const CORE_FIELDS: [&str; 7] = [
    "description",
    "amount",
    "transaction_date",
    "currency_code",
    "account_id",
    "creditor_name",
    "debtor_name",
];

/// `TransactionWriteRules::lockedCoreFields`: the core fields sent that this transaction can't
/// change. A part of a split takes none, a bank's or an import's only its day and description.
pub(crate) fn locked_core_fields(transaction: &Transaction, input: &ApiInput) -> Vec<&'static str> {
    let sent = CORE_FIELDS.into_iter().filter(|field| input.has(field));
    if transaction.is_split_part() {
        return sent.collect();
    }
    if transaction.source != TransactionSource::ManuallyCreated {
        return sent
            .filter(|field| !matches!(*field, "description" | "transaction_date"))
            .collect();
    }

    Vec::new()
}

/// `TransactionWriteRules::lockedCoreFieldError`: why `locked` can't change. `labels_hint` ends the
/// message, naming where the labels are changed.
pub(crate) fn locked_core_field_error(transaction: &Transaction, locked: &[&str], labels_hint: &str) -> Option<String> {
    if locked.is_empty() {
        return None;
    }
    let fields = locked.join(", ");

    Some(if transaction.is_split_part() {
        format!(
            "This transaction is one part of a split, so it cannot change {fields} — those come from the original. Notes and category_id can still be edited here{labels_hint}."
        )
    } else {
        format!(
            "Only manually-created transactions can change {fields}. This one came from a bank or import, so those fields are locked; transaction_date, description, notes and category_id can still be edited here{labels_hint}."
        )
    })
}

/// The moment a new transaction holds and the day its row gets, for a validated
/// `transaction_date`. `TransactionWriter::create` hands the date sent to the model as it is:
/// MySQL reads it into the row, while the model reads it as Eloquent's date cast does (a number
/// is a Unix timestamp), and answers with that. A date MySQL refuses fails the insert.
pub(crate) fn created_day(sent: &str) -> laravel::Result<(date_parsing::Moment, Date)> {
    let held = date_parsing::eloquent_date(sent, laravel::now().timestamp()).or_abort(500)?;

    Ok((held, mysql_date::stored(sent).or_abort(500)?))
}

/// The day an edit writes for a validated `transaction_date`: `Carbon::parse` of it, stored as
/// `Y-m-d H:i:s` where it was read.
fn edited_day(value: &Value) -> laravel::Result<EditedDay> {
    let moment = date_parsing::carbon_parse(&cast_to_string(value), laravel::now().timestamp()).or_abort(500)?;
    let written = moment.date_time_string();

    Ok(EditedDay {
        day: mysql_date::stored(&written).or_abort(500)?,
        at_midnight: written.ends_with(" 00:00:00"),
    })
}

/// An optional text field as an edit writes it: `filled` or cleared, left alone when not sent.
fn optional_text(input: &ApiInput, field: &str) -> Sometimes<Option<String>> {
    match input.get(field) {
        Some(value) => Sometimes::Present(filled_text(Some(value))),
        None => Sometimes::Missing,
    }
}

/// `$request->boolean('update_balance')`.
pub(crate) fn balance_asked(input: &ApiInput) -> bool {
    input.get("update_balance").is_some_and(boolean_input)
}

/// A write's answer: the row as it now is, and whether a balance moved.
async fn written(id: Uuid, balance_updated: bool) -> laravel::Result<Json<Value>> {
    let transaction = with_resource_relations(Transaction::query())
        .filter(Transaction::id.eq(id))
        .first()
        .await?
        .or_abort(404)?;

    Ok(Json(json!({
        "data": shown(&transaction).await?,
        "balance_updated": balance_updated,
    })))
}
