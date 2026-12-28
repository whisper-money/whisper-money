//! `App\Http\Controllers\TransactionController`'s single-row writes: `store`, `update` and
//! `destroy`, which the transactions page, the edit dialog and the importer call as JSON.

use std::collections::HashSet;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::{Sometimes, ValidatesRequest};
use serde_json::{Value, json};

use crate::actions::transactions;
use crate::enums::{CategorySource, TransactionSource};
use crate::events::{TransactionCreated, TransactionUpdated};
use crate::http::handlers::api_v1::input::{self, ApiInput, Rule, Validator, int_value, cast_to_string};
use crate::http::handlers::api_v1::transactions::{balance_asked, created_day};
use crate::http::handlers::api_v1::{enum_from, enum_values};
use crate::jobs::banking::RecalculateHistoricalBalancesJob;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, AccountBalance, Category, Label, Transaction, TransactionPolicy, User};
use crate::rules::TransactionShare;
use crate::services::ai::override_handler::CategoryOverrideHandler;
use crate::services::banking::balance_sync;
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::forecast::recurring;
use crate::services::manual_balance::{self, BalanceContribution};
use crate::support::{mysql_date, date_parsing};

/// The optional text of a transaction, each at most this long but the notes.
const MAX_TEXT: i64 = 255;
pub(super) const LABEL_NOT_OWNED: &str = "One or more selected labels do not exist or do not belong to you.";

/// What the rules look up in the database, read before the fields are checked.
struct Lookups {
    account_owned: bool,
    category_owned: bool,
    /// The labels sent that are the user's, deleted ones included, as `exists` counts them.
    labels_owned: HashSet<Uuid>,
    /// The archived labels sent, whoever's they are, that the row doesn't carry already.
    labels_archived: Vec<Label>,
}

impl Lookups {
    /// `carried` are the labels the row has before the edit, which it may keep once archived.
    async fn read(user: &User, input: &ApiInput, carried: &[Uuid]) -> laravel::Result<Self> {
        let account_owned = match input.get("account_id").and_then(input::uuid_value) {
            Some(id) => {
                Account::query()
                    .filter(Account::id.eq(id) & Account::user_id.eq(user.id))
                    .exists()
                    .await?
            }
            None => false,
        };
        let category_owned = match input.get("category_id").and_then(input::uuid_value) {
            Some(id) => {
                Category::query()
                    .filter(Category::id.eq(id) & Category::user_id.eq(user.id))
                    .exists()
                    .await?
            }
            None => false,
        };
        let label_ids = sent_labels(input);
        let labels = if label_ids.is_empty() {
            Vec::new()
        } else {
            Label::query().filter(Label::id.is_in(label_ids)).get().await?
        };

        Ok(Self {
            account_owned,
            category_owned,
            labels_owned: labels
                .iter()
                .filter(|label| label.user_id == user.id)
                .map(|label| label.id)
                .collect(),
            labels_archived: labels
                .into_iter()
                .filter(|label| label.is_archived() && !label.is_deleted() && !carried.contains(&label.id))
                .collect(),
        })
    }

    /// `userOwned('labels')`.
    fn label_refusal(&self, value: &Value) -> Option<String> {
        let owned = input::uuid_value(value).is_some_and(|id| self.labels_owned.contains(&id));

        (!owned).then(|| LABEL_NOT_OWNED.to_owned())
    }

    /// `AssignableLabel`.
    fn archived_refusal(&self, value: &Value) -> Option<String> {
        let id = input::uuid_value(value)?;

        self.labels_archived
            .iter()
            .find(|label| label.id == id)
            .map(Label::archived_message)
    }
}

/// The ids of the labels sent, those that are one.
fn sent_labels(input: &ApiInput) -> Vec<Uuid> {
    input
        .list("label_ids")
        .into_iter()
        .filter_map(input::uuid_value)
        .collect()
}

/// `exists` with its lookup already made, refused with `message`.
fn owned(found: bool, message: &'static str) -> impl Fn(&Value) -> Option<String> {
    move |_| (!found).then(|| message.to_owned())
}

/// A rule's own check under the request's message for it.
fn worded(check: impl Fn(&Value) -> Option<String>, message: &'static str) -> impl Fn(&Value) -> Option<String> {
    move |value| check(value).map(|_| message.to_owned())
}

/// `StoreTransactionRequest`.
// @parity form-request:App\Http\Requests\StoreTransactionRequest
async fn validate_store(user: &User, input: &ApiInput) -> laravel::Result<()> {
    let lookups = Lookups::read(user, input, &[]).await?;
    let sources = enum_values(&TransactionSource::ALL);
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    let account = owned(
        lookups.account_owned,
        "The selected account does not exist or does not belong to you.",
    );
    let category = owned(
        lookups.category_owned,
        "The selected category does not exist or does not belong to you.",
    );
    let date = worded(input::date, "The transaction date must be a valid date.");
    let label = |value: &Value| lookups.label_refusal(value);
    let archived = |value: &Value| lookups.archived_refusal(value);

    let mut validator = Validator::new(input);
    for (rule, message) in [
        ("account_id.required", "The account is required."),
        ("description.required", "The description is required."),
        ("transaction_date.required", "The transaction date is required."),
        ("amount.required", "The amount is required."),
        ("amount.integer", "The amount must be an integer."),
        ("currency_code.required", "The currency code is required."),
        ("currency_code.size", "The currency code must be exactly 3 characters."),
        ("source.required", "The transaction source is required."),
    ] {
        validator.message(rule, message);
    }
    validator
        .field("id", &[Rule::Sometimes, Rule::Check(&input::uuid)])
        .field("account_id", &[Rule::Required, Rule::Exists(&account)])
        .field("category_id", &[Rule::Nullable, Rule::Exists(&category)])
        .field("description", &[Rule::Required, Rule::String])
        .field(
            "transaction_date",
            &[Rule::Required, Rule::Check(&date), Rule::Check(&input::storable_date)],
        )
        .field("amount", &[Rule::Required, Rule::Integer])
        .field("currency_code", &[Rule::Required, Rule::String, Rule::Size(3)]);
    text_rules(&mut validator);
    validator
        .field("source", &[Rule::Required, Rule::OneOf(&sources)])
        .field(
            "external_transaction_id",
            &[Rule::Nullable, Rule::String, Rule::Max(MAX_TEXT)],
        )
        .field("label_ids", &[Rule::Nullable, Rule::Array]);
    // A CSV import brings in history, so a label its rows carry is assigned even when it has been
    // archived since.
    let imported = input.text("source") == Some("imported");
    let mut label_rules = vec![Rule::String, Rule::Check(&input::uuid), Rule::Exists(&label)];
    if !imported {
        label_rules.push(Rule::Check(&archived));
    }
    validator.items("label_ids", &label_rules).finish()
}

fn text_rules(validator: &mut Validator<'_>) {
    validator
        .field("notes", &[Rule::Nullable, Rule::String])
        .field("creditor_name", &[Rule::Nullable, Rule::String, Rule::Max(MAX_TEXT)])
        .field("debtor_name", &[Rule::Nullable, Rule::String, Rule::Max(MAX_TEXT)]);
}

/// `UpdateTransactionRequest`. The amount, account and currency only change on a row the user typed
/// in, and the date on anything but a part of a split: what the row locks has no rule, so it is
/// ignored whatever it holds.
// @parity form-request:App\Http\Requests\UpdateTransactionRequest
async fn validate_update(user: &User, transaction: &Transaction, input: &ApiInput) -> laravel::Result<()> {
    let carried: Vec<Uuid> = if sent_labels(input).is_empty() {
        Vec::new()
    } else {
        let carried = transaction.labels().get().await?;
        carried.iter().map(|label| label.id).collect()
    };
    let lookups = Lookups::read(user, input, &carried).await?;
    let account = owned(lookups.account_owned, "The selected :attribute is invalid.");
    let category = owned(lookups.category_owned, "The selected category does not exist.");
    let label = |value: &Value| lookups.label_refusal(value);
    let archived = |value: &Value| lookups.archived_refusal(value);
    let [numeric, between, decimals] =
        TransactionShare::ALL.map(|rule| move |value: &Value| rule.refusal(value).map(str::to_owned));

    let mut validator = Validator::new(input);
    validator
        .field("category_id", &[Rule::Nullable, Rule::Exists(&category)])
        .field("description", &[Rule::Sometimes, Rule::String]);
    text_rules(&mut validator);
    validator.field("label_ids", &[Rule::Nullable, Rule::Array]).field(
        "ownership_percentage",
        &[
            Rule::Nullable,
            Rule::Check(&numeric),
            Rule::Check(&between),
            Rule::Check(&decimals),
        ],
    );
    if !transaction.is_split_part() {
        validator.field(
            "transaction_date",
            &[
                Rule::Sometimes,
                Rule::Check(&input::date),
                Rule::Check(&input::storable_date),
            ],
        );
    }
    if is_manually_editable(transaction) {
        validator
            .field("account_id", &[Rule::Sometimes, Rule::Exists(&account)])
            .field("amount", &[Rule::Sometimes, Rule::Integer])
            .field("currency_code", &[Rule::Sometimes, Rule::String, Rule::Size(3)]);
    }
    validator
        .items(
            "label_ids",
            &[
                Rule::Required,
                Rule::String,
                Rule::Check(&input::uuid),
                Rule::Exists(&label),
                Rule::Check(&archived),
            ],
        )
        .finish()
}

/// Records a transaction, its labels and, when asked, its move of a manual account's balance. A
/// row dated inside a connected account's walked balance history queues that walk again.
// @parity route:POST /transactions
pub async fn store(Authenticated(user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    validate_store(&user, &input).await?;

    let source: TransactionSource = input.text("source").and_then(enum_from).or_abort(422)?;
    let sent_date = input.get("transaction_date").map(cast_to_string).unwrap_or_default();
    let (held, stored_date) = created_day(&sent_date)?;
    let text = |field: &str| input.text(field).map(str::to_owned);

    let mut create = Transaction::create()
        .user_id(user.id)
        .account_id(input.get("account_id").and_then(input::uuid_value).or_abort(422)?)
        .description(text("description").unwrap_or_default())
        .transaction_date(stored_date)
        .amount(input.get("amount").map(int_value).unwrap_or_default())
        .currency_code(text("currency_code").unwrap_or_default())
        .source(source)
        .external_transaction_id(text("external_transaction_id"))
        .category_id(input.get("category_id").and_then(input::uuid_value))
        .notes(text("notes"))
        .creditor_name(text("creditor_name"))
        .debtor_name(text("debtor_name"));
    if let Some(id) = input.get("id").and_then(input::uuid_value) {
        create = create.id(id);
    }
    let created = create.await?;
    // PHP goes on with the model it saved, which reads the date sent as Eloquent does.
    let transaction = Transaction {
        transaction_date: held.date().unwrap_or(stored_date),
        ..created
    };

    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;

    if input.get("label_ids").is_some_and(|labels| !labels.is_null()) {
        transaction.sync_labels(sent_labels(&input)).await?;
    }

    if balance_asked(&input) {
        manual_balance::apply_created(&BalanceContribution::from(&transaction)).await?;
    }
    recalculate_balance_history_if_backdated(&transaction).await?;
    // A file import posts its rows one at a time: forgetting on each keeps the recurring charges
    // from being frozen on a partial history.
    if source == TransactionSource::Imported
        && let Some(space_id) = transaction.space_id
    {
        recurring::forget(user.id, space_id).await?;
    }

    let mut written = with_labels(transaction.id).await?;
    let data = written.as_object_mut().or_abort(500)?;
    // PHP answers with the model the rules listener changed: the category and notes a rule wrote.
    let ruled = |key: &str| match key {
        "category_id" | "category_source" => data.get("category_id") != Some(&json!(transaction.category_id)),
        "notes" => data.get("notes") != Some(&json!(transaction.notes)),
        _ => false,
    };
    let ruled: Vec<String> = data.keys().filter(|key| ruled(key)).cloned().collect();
    data.retain(|key, _| answers_with(&input, key) || ruled.contains(key));
    data.insert("transaction_date".to_owned(), json!(held.date_string()));

    Ok((StatusCode::CREATED, Json(json!({ "data": written }))).into_response())
}

/// Queues a walk of a connected account's derived balances again when a transaction the walk
/// subtracts lands before the newest balance: every earlier day moves.
async fn recalculate_balance_history_if_backdated(transaction: &Transaction) -> laravel::Result<()> {
    if !balance_sync::WALKED_SOURCES.contains(&transaction.source) {
        return Ok(());
    }
    // The relation leaves a deleted account out, as PHP's soft-delete scope does.
    let account = transaction.account().first().await?;
    let Some(account) = account.filter(|account| account.deleted_at.is_none() && account.is_connected()) else {
        return Ok(());
    };
    let newest = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date.desc())
        .value(AccountBalance::balance_date)
        .await?;
    if newest.is_some_and(|newest| transaction.transaction_date < newest) {
        RecalculateHistoricalBalancesJob::queue_for(&account).await?;
    }

    Ok(())
}

/// Whether the created row's array carries `key`. PHP answers with the model it just saved, so only
/// the columns it filled from the input, the owner and what the insert itself set.
fn answers_with(input: &ApiInput, key: &str) -> bool {
    match key {
        "id" | "user_id" | "account_id" | "description" | "source_description" | "transaction_date" | "amount"
        | "currency_code" | "source" | "created_at" | "updated_at" | "labels" => true,
        "category_id" | "notes" | "creditor_name" | "debtor_name" => input.has(key),
        _ => false,
    }
}

/// Edits a transaction and its labels, moving a manual account's balance off the old values and
/// onto the new ones when asked. A new category over an AI or rule assignment is learned from
/// first, and the rule now carrying the correction is answered as `learned_rule`.
// @parity route:PATCH /transactions/{transaction}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut transaction: Transaction,
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    validate_update(&user, &transaction, &input).await?;
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let labels = input.has("label_ids").then(|| sent_labels(&input));
    let new_category = input
        .sent("category_id", input::uuid_value)
        .present()
        .copied()
        .filter(|category_id| *category_id != transaction.category_id);
    let learned_rule = match new_category {
        Some(category_id) => {
            CategoryOverrideHandler::default()
                .record(&transaction, category_id)
                .await?
        }
        None => None,
    };
    let original = transaction.clone();

    let mut edit = transaction.update();
    if let Some(category_id) = new_category {
        edit = edit
            .category_id(category_id)
            .category_source(category_id.map(|_| CategorySource::Manual))
            .ai_confidence(None::<laravel::numeric::Decimal>)
            .categorized_by_rule_id(None::<Uuid>);
    }
    if let Some(description) = input.text("description") {
        edit = edit.description(description.to_owned());
    }
    if let Sometimes::Present(notes) = input.sent("notes", input::text_value) {
        edit = edit.notes(notes);
    }
    if let Sometimes::Present(creditor_name) = input.sent("creditor_name", input::text_value) {
        edit = edit.creditor_name(creditor_name);
    }
    if let Sometimes::Present(debtor_name) = input.sent("debtor_name", input::text_value) {
        edit = edit.debtor_name(debtor_name);
    }
    if let Sometimes::Present(share) = input.sent("ownership_percentage", TransactionShare::read) {
        edit = edit.ownership_percentage(share);
    }
    let new_day = match input.get("transaction_date").filter(|_| !original.is_split_part()) {
        Some(date) => edited_day(&original, &cast_to_string(date))?,
        None => None,
    };
    if let Some(EditedDay { stored, .. }) = new_day {
        // Written even within the same day, so the row is touched whatever the database stores.
        edit = edit
            .transaction_date(stored)
            .updated_at(Some(laravel::now().timestamp()));
        if original.source != TransactionSource::ManuallyCreated && original.source_date.is_none() {
            edit = edit.source_date(Some(original.transaction_date));
        }
    }
    if is_manually_editable(&original) {
        if let Some(account_id) = input.get("account_id").and_then(input::uuid_value) {
            edit = edit.account_id(account_id);
        }
        if let Some(amount) = input.get("amount") {
            edit = edit.amount(int_value(amount));
        }
        if let Some(currency_code) = input.text("currency_code") {
            edit = edit.currency_code(currency_code.to_owned());
        }
    }
    edit.await?;
    // PHP goes on with the model it saved, as it does on a new row.
    if let Some(EditedDay { held, .. }) = new_day {
        transaction.transaction_date = held;
    }

    if let Some(labels) = labels {
        transaction.sync_labels(labels).await?;
    }
    let mut changed = transactions::written_columns(&original, &transaction, new_day.is_some());
    if changed.is_empty() && input.has("label_ids") {
        transaction
            .update()
            .updated_at(Some(laravel::now().timestamp()))
            .await?;
        changed.push("updated_at");
    }
    if !changed.is_empty() {
        TransactionUpdated {
            transaction: transaction.clone(),
            changed: changed.iter().map(|column| (*column).to_owned()).collect(),
        }
        .dispatch()
        .await?;
    }
    // Budget amounts are snapshots: a new share only reaches them if something rewrites them. PHP
    // hooks every save; this is the only one that can change the share (the bulk edit reweighs
    // itself).
    // @parity observer:App\Models\Transaction::updated
    if changed.contains(&"ownership_percentage") {
        BudgetTransactions::default()
            .reweigh_transaction_snapshots(vec![transaction.id])
            .await?;
    }

    if balance_asked(&input) {
        transactions::move_balance(&original, &transaction, new_day.is_some()).await?;
    }

    Ok(Json(json!({
        "data": with_labels(transaction.id).await?,
        "learned_rule": learned_rule.map(|rule| json!({
            "id": rule.id,
            "title": rule.title,
            "category_id": rule.action_category_id,
        })),
    }))
    .into_response())
}

/// The day an edit of the date sets: the one its row gets, as the database reads the date sent, and
/// the one the model holds, as Eloquent does.
struct EditedDay {
    stored: Date,
    held: Date,
}

/// What a validated `transaction_date` changes, `None` when nothing: the attribute holds the date as
/// sent, so a time of day changes it even when the day stays.
fn edited_day(original: &Transaction, sent: &str) -> laravel::Result<Option<EditedDay>> {
    let held = date_parsing::eloquent_date(sent, laravel::now().timestamp()).or_abort(500)?;
    if held.date_time_string() == format!("{} 00:00:00", original.transaction_date) {
        return Ok(None);
    }
    let stored = mysql_date::stored(sent).or_abort(500)?;

    Ok(Some(EditedDay {
        stored,
        held: held.date().unwrap_or(stored),
    }))
}

#[laravel::input]
pub struct DestroyTransaction {
    update_balance: Option<Value>,
}

impl ValidatesRequest for DestroyTransaction {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

/// Soft-deletes a transaction, taking it back off a manual account's balance when asked. A part
/// of a split stays: removed on its own, the rest would no longer add up.
// @parity route:DELETE /transactions/{transaction}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    transaction: Transaction,
    Valid(form): Valid<DestroyTransaction>,
) -> laravel::Result<Response> {
    user.authorize(TransactionPolicy::delete, &transaction).await?;

    if transaction.is_split_part() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "This transaction is part of a split. Merge the split back before deleting it.",
            })),
        )
            .into_response());
    }

    transactions::delete(transaction, is_true(form.update_balance.as_ref())).await?;

    Ok(Json(json!({ "message": "Transaction deleted successfully" })).into_response())
}

/// A row the user typed in and that isn't a part of a split: its amount, account and currency
/// are theirs to change.
fn is_manually_editable(transaction: &Transaction) -> bool {
    !transaction.is_split_part() && transaction.source == TransactionSource::ManuallyCreated
}

/// The row as PHP's `fresh()->load('labels')` serializes it.
pub(super) async fn with_labels(id: Uuid) -> laravel::Result<Value> {
    let transaction = Transaction::query()
        .filter(Transaction::id.eq(id))
        .with(Transaction::labels)
        .first()
        .await?
        .or_abort(404)?;

    Ok(serde_json::to_value(transaction)?)
}

/// PHP's `$request->boolean()`.
fn is_true(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_i64() == Some(1),
        Some(Value::String(text)) => matches!(text.to_lowercase().as_str(), "1" | "true" | "on" | "yes"),
        _ => false,
    }
}
