//! `App\Http\Controllers\TransactionController`'s single-row writes: `store`, `update` and
//! `destroy`, which the transactions page, the edit dialog and the importer call as JSON.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidRequest, ValidatesRequest};
use serde_json::{Value, json};

use crate::actions::transactions;
use crate::enums::{CategorySource, TransactionSource};
use crate::events::{TransactionCreated, TransactionUpdated};
use crate::jobs::banking::RecalculateHistoricalBalancesJob;
use crate::models::concerns::Archivable;
use crate::models::{Account, AccountBalance, Category, Label, Transaction, TransactionPolicy, User};
use crate::rules::{StorableDate, TransactionShare, parse_day};
use crate::services::ai::override_handler::CategoryOverrideHandler;
use crate::services::banking::balance_sync;
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::forecast::recurring;
use crate::services::manual_balance::{self, BalanceContribution};

/// `StoreTransactionRequest`.
///
/// Partial: see [`StorableDate`] for the dates it refuses that PHP takes.
// @parity form-request:App\Http\Requests\StoreTransactionRequest partial
#[laravel::input]
pub struct StoreTransaction {
    #[validate(uuid)]
    id: Sometimes<String>,
    #[validate(
        required.message("The account is required."),
        invalid = "The selected account does not exist or does not belong to you."
    )]
    account_id: Uuid,
    #[validate(invalid = "The selected category does not exist or does not belong to you.")]
    category_id: Sometimes<Option<Uuid>>,
    #[validate(required.message("The description is required."))]
    description: String,
    #[validate(
        required.message("The transaction date is required."),
        StorableDate.message("The transaction date must be a valid date.")
    )]
    transaction_date: String,
    #[validate(
        required.message("The amount is required."),
        invalid = "The amount must be an integer."
    )]
    amount: i64,
    #[validate(
        required.message("The currency code is required."),
        min_length(3).message("The currency code must be exactly 3 characters."),
        max_length(3).message("The currency code must be exactly 3 characters.")
    )]
    currency_code: String,
    notes: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    creditor_name: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    debtor_name: Sometimes<Option<String>>,
    /// Text rather than [`TransactionSource`]: a value outside the enum must not stop the
    /// account and category checks of [`ValidatesRequest::rules`] from running, as PHP reports
    /// every field at once.
    #[validate(
        required.message("The transaction source is required."),
        one_of(["manually_created", "imported", "enablebanking", "wise"]).message("The selected source is invalid.")
    )]
    source: String,
    #[validate(max_length(255))]
    external_transaction_id: Option<String>,
    #[validate(each(uuid))]
    label_ids: Option<Vec<String>>,
    update_balance: Option<Value>,
}

impl ValidatesRequest for StoreTransaction {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;

        Ok(rules
            .field(
                "account_id",
                [Rule::exists(Account::id)
                    .filter(Account::user_id.eq(user.id))
                    .message("The selected account does not exist or does not belong to you.")],
            )
            .field(
                "category_id",
                [Rule::exists(Category::id)
                    .filter(Category::user_id.eq(user.id))
                    .message("The selected category does not exist or does not belong to you.")],
            ))
    }
}

/// `UpdateTransactionRequest`. The amount, account and currency only change on a row the user typed
/// in, and the date on anything but a part of a split: [`update`] drops what the row locks, as
/// PHP's rules leave those fields out.
///
/// Partial: a locked field is still type-checked here, where PHP ignores it whatever it holds; and
/// see [`StorableDate`] for the dates it refuses that PHP takes.
// @parity form-request:App\Http\Requests\UpdateTransactionRequest partial
#[laravel::input]
pub struct UpdateTransaction {
    #[validate(invalid = "The selected category does not exist.")]
    category_id: Sometimes<Option<Uuid>>,
    description: Sometimes<String>,
    notes: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    creditor_name: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    debtor_name: Sometimes<Option<String>>,
    #[validate(each(required, uuid))]
    label_ids: Sometimes<Option<Vec<String>>>,
    #[validate(TransactionShare::Numeric, TransactionShare::Between, TransactionShare::Decimals)]
    ownership_percentage: Sometimes<Option<Value>>,
    #[validate(StorableDate)]
    transaction_date: Sometimes<String>,
    #[validate(invalid = "The selected account id is invalid.")]
    account_id: Sometimes<Uuid>,
    #[validate(invalid = "The amount field must be an integer.")]
    amount: Sometimes<i64>,
    #[validate(
        min_length(3).message("The currency code field must be 3 characters."),
        max_length(3).message("The currency code field must be 3 characters.")
    )]
    currency_code: Sometimes<String>,
    update_balance: Option<Value>,
}

impl ValidatesRequest for UpdateTransaction {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let transaction: Transaction = request.model("transaction").await?;

        let rules = rules.field(
            "category_id",
            [Rule::exists(Category::id)
                .filter(Category::user_id.eq(user.id))
                .message("The selected category does not exist.")],
        );
        if !is_manually_editable(&transaction) {
            return Ok(rules);
        }

        Ok(rules.field(
            "account_id",
            [Rule::exists(Account::id).filter(Account::user_id.eq(user.id))],
        ))
    }
}

/// Records a transaction, its labels and, when asked, its move of a manual account's balance. A
/// row dated inside a connected account's walked balance history queues that walk again.
// @parity route:POST /transactions
pub async fn store(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<StoreTransaction>,
) -> laravel::Result<Response> {
    let (form, _request) = input.into_parts();
    let label_ids = form.label_ids.clone().unwrap_or_default();
    let source: TransactionSource = serde_json::from_value(json!(form.source))?;
    let archived_allowed = source == TransactionSource::Imported;
    let labels = owned_labels(&user, &label_ids, &[], archived_allowed).await?;
    let date = parse_day(&form.transaction_date).or_abort(422)?;

    let mut create = Transaction::create()
        .user_id(user.id)
        .account_id(form.account_id)
        .description(form.description.clone())
        .transaction_date(date)
        .amount(form.amount)
        .currency_code(form.currency_code.clone())
        .source(source)
        .external_transaction_id(form.external_transaction_id.clone())
        .category_id(form.category_id.present().cloned().flatten())
        .notes(form.notes.present().cloned().flatten())
        .creditor_name(form.creditor_name.present().cloned().flatten())
        .debtor_name(form.debtor_name.present().cloned().flatten());
    if let Some(id) = form.id.present().and_then(|id| id.parse::<Uuid>().ok()) {
        create = create.id(id);
    }
    let transaction = create.await?;

    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;

    if form.label_ids.is_some() {
        transaction.sync_labels(labels).await?;
    }

    if is_true(form.update_balance.as_ref()) {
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
    data.retain(|key, _| form.sent(key) || ruled.contains(key));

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

impl StoreTransaction {
    /// Whether the created row's array carries `key`. PHP answers with the model it just saved, so
    /// only the columns it filled from the input, the owner and what the insert itself set.
    fn sent(&self, key: &str) -> bool {
        match key {
            "id" | "user_id" | "account_id" | "description" | "source_description" | "transaction_date" | "amount"
            | "currency_code" | "source" | "created_at" | "updated_at" | "labels" => true,
            "category_id" => !self.category_id.is_missing(),
            "notes" => !self.notes.is_missing(),
            "creditor_name" => !self.creditor_name.is_missing(),
            "debtor_name" => !self.debtor_name.is_missing(),
            _ => false,
        }
    }
}

/// Edits a transaction and its labels, moving a manual account's balance off the old values and
/// onto the new ones when asked. A new category over an AI or rule assignment is learned from
/// first, and the rule now carrying the correction is answered as `learned_rule`.
// @parity route:PATCH /transactions/{transaction}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut transaction: Transaction,
    input: ValidRequest<UpdateTransaction>,
) -> laravel::Result<Response> {
    let (form, _request) = input.into_parts();
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let label_ids = form.label_ids.present().cloned();
    let labels = match &label_ids {
        Some(ids) => {
            let ids = ids.clone().unwrap_or_default();
            let carried = transaction.labels_with_trashed().get().await?;
            let carried: Vec<Uuid> = carried.iter().map(|label| label.id).collect();
            Some(owned_labels(&user, &ids, &carried, false).await?)
        }
        None => None,
    };
    let new_category = form
        .category_id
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
    if let Sometimes::Present(description) = form.description {
        edit = edit.description(description);
    }
    if let Sometimes::Present(notes) = form.notes {
        edit = edit.notes(notes);
    }
    if let Sometimes::Present(creditor_name) = form.creditor_name {
        edit = edit.creditor_name(creditor_name);
    }
    if let Sometimes::Present(debtor_name) = form.debtor_name {
        edit = edit.debtor_name(debtor_name);
    }
    if let Sometimes::Present(share) = form.ownership_percentage {
        edit = edit.ownership_percentage(share.as_ref().and_then(TransactionShare::read));
    }
    if !original.is_split_part()
        && let Some(date) = form.transaction_date.present().and_then(|date| parse_day(date))
    {
        edit = edit.transaction_date(date);
    }
    if is_manually_editable(&original) {
        if let Sometimes::Present(account_id) = form.account_id {
            edit = edit.account_id(account_id);
        }
        if let Sometimes::Present(amount) = form.amount {
            edit = edit.amount(amount);
        }
        if let Sometimes::Present(currency_code) = form.currency_code {
            edit = edit.currency_code(currency_code);
        }
    }
    edit.await?;

    if let Some(labels) = labels {
        transaction.sync_labels(labels).await?;
    }
    let mut changed = transactions::changed_columns(&original, &transaction);
    if changed.is_empty() && label_ids.is_some() {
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

    if is_true(form.update_balance.as_ref()) {
        manual_balance::reapply(
            &BalanceContribution::from(&original),
            &BalanceContribution::from(&transaction),
        )
        .await?;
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

/// The labels `ids` name, refused one by one as PHP's `label_ids.*` rules do: each must be one of
/// the user's (deleted ones included, as `exists` counts them), and not archived unless `carried`
/// already holds it or `archived_allowed` (a CSV import brings in history).
async fn owned_labels(
    user: &User,
    ids: &[String],
    carried: &[Uuid],
    archived_allowed: bool,
) -> laravel::Result<Vec<Uuid>> {
    let mut errors = InvalidInput::new();
    let labels = check_labels(&mut errors, "label_ids", user, ids, carried, archived_allowed).await?;
    if !errors.is_empty() {
        return Err(errors.into());
    }

    Ok(labels)
}

/// [`owned_labels`], adding the errors under `{field}.{index}` to `errors` for the caller to report
/// with its other fields.
pub(super) async fn check_labels(
    errors: &mut InvalidInput,
    field: &str,
    user: &User,
    ids: &[String],
    carried: &[Uuid],
    archived_allowed: bool,
) -> laravel::Result<Vec<Uuid>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let parsed: Vec<Option<Uuid>> = ids.iter().map(|id| id.parse().ok()).collect();
    let owned = Label::query()
        .filter(Label::user_id.eq(user.id) & Label::id.is_in(parsed.iter().flatten().copied().collect::<Vec<_>>()))
        .get()
        .await?;

    let mut labels = Vec::with_capacity(ids.len());
    for (index, id) in parsed.into_iter().enumerate() {
        let field = format!("{field}.{index}");
        let Some(label) = id.and_then(|id| owned.iter().find(|label| label.id == id)) else {
            errors.add(
                field,
                "One or more selected labels do not exist or do not belong to you.",
            );
            continue;
        };
        if label.is_archived() && !archived_allowed && !carried.contains(&label.id) {
            errors.add(field, label.archived_message());
            continue;
        }
        labels.push(label.id);
    }

    Ok(labels)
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
