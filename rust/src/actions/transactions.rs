//! `App\Services\Transactions\TransactionWriter` and `TransactionLabeler`: writing a
//! transaction from the public API. The deletion is the transactions page's too.

use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::Sometimes;

use crate::enums::{CategorySource, TransactionSource};
use crate::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use crate::jobs::ReassignTransactionsToBudgets;
use crate::models::{Account, Space, Transaction, User};
use crate::services::manual_balance::{self, BalanceContribution};

/// The fields of a transaction recorded by hand, as `TransactionWriter::create` reads them: the
/// optional text already `filled` or `None`.
pub struct NewTransaction {
    pub description: String,
    /// The day the transaction holds once written.
    pub transaction_date: Date,
    /// The day its row gets, when the database reads the date sent otherwise than the model does
    /// (`TransactionWriter::create` hands MySQL the string as sent); `None` when they agree.
    pub stored_date: Option<Date>,
    pub amount: i64,
    /// The account's own when `None`.
    pub currency_code: Option<String>,
    pub category_id: Option<Uuid>,
    pub notes: Option<String>,
    pub creditor_name: Option<String>,
    pub debtor_name: Option<String>,
}

/// Records a transaction in `account`, with its labels, applying it to the account's balance when
/// asked. Returns it with whether a balance moved: the account may not own its balance.
///
/// # Errors
///
/// Fails when the row, its labels or the balances can't be written.
pub async fn create(
    user: &User,
    space: &Space,
    account: &Account,
    fields: NewTransaction,
    label_ids: Vec<Uuid>,
    update_balance: bool,
) -> laravel::Result<(Transaction, bool)> {
    let currency_code = fields
        .currency_code
        .map_or_else(|| account.currency_code.clone(), |code| code.to_uppercase());
    let transaction = Transaction::create()
        .user_id(user.id)
        .space_id(Some(space.id))
        .account_id(account.id)
        .category_id(fields.category_id)
        .category_source(fields.category_id.map(|_| CategorySource::Manual))
        .description(fields.description)
        .transaction_date(fields.stored_date.unwrap_or(fields.transaction_date))
        .amount(fields.amount)
        .currency_code(currency_code)
        .notes(fields.notes)
        .creditor_name(fields.creditor_name)
        .debtor_name(fields.debtor_name)
        .source(TransactionSource::ManuallyCreated)
        .await?;
    let transaction = Transaction {
        transaction_date: fields.transaction_date,
        ..transaction
    };
    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;

    if !label_ids.is_empty() {
        transaction.sync_labels(label_ids).await?;
    }

    let balance_updated =
        update_balance && manual_balance::apply_created(&BalanceContribution::from(&transaction)).await?;

    Ok((transaction, balance_updated))
}

/// What an edit sends, each field left alone when missing; the optional text already `filled`
/// or `None`.
#[derive(Default)]
pub struct TransactionChanges {
    pub description: Option<String>,
    pub amount: Option<i64>,
    pub transaction_date: Option<EditedDay>,
    pub currency_code: Option<String>,
    pub account_id: Option<Uuid>,
    pub notes: Sometimes<Option<String>>,
    pub creditor_name: Sometimes<Option<String>>,
    pub debtor_name: Sometimes<Option<String>>,
    pub category_id: Sometimes<Option<Uuid>>,
}

/// The day an edit sets, with whether the moment it was read from is midnight: the model holds
/// the moment, so a time of day changes the attribute even when the day stays.
#[derive(Debug, Clone, Copy)]
pub struct EditedDay {
    pub day: Date,
    pub at_midnight: bool,
}

/// Edits the transaction, moving a manual account's balance off its old account, day and amount
/// and onto the new ones when asked and they changed: `TransactionWriter::update`. A new category
/// is a manual choice, which forgets how it was guessed; unlike the page's edit, it learns no rule.
/// Returns the row with whether a balance moved.
///
/// # Errors
///
/// Fails when the row or the balances can't be written.
pub async fn update(
    transaction: Transaction,
    changes: TransactionChanges,
    update_balance: bool,
) -> laravel::Result<(Transaction, bool)> {
    let original = transaction.clone();
    let mut transaction = transaction;

    let mut edit = transaction.update();
    let mut edited = false;
    macro_rules! set {
        ($column:ident, $value:expr) => {{
            let value = $value;
            if value != original.$column {
                edit = edit.$column(value);
                edited = true;
            }
        }};
    }
    if let Some(description) = changes.description {
        set!(description, description);
    }
    if let Some(amount) = changes.amount {
        set!(amount, amount);
    }
    let mut day_rewritten = false;
    if let Some(EditedDay { day, at_midnight }) = changes.transaction_date {
        if at_midnight {
            set!(transaction_date, day);
        } else {
            // PHP writes it even within the same day, so the row is touched whatever MySQL stores.
            edit = edit.transaction_date(day).updated_at(laravel::now());
            edited = true;
            day_rewritten = true;
        }
    }
    if let Some(code) = changes.currency_code {
        set!(currency_code, code.to_uppercase());
    }
    if let Some(account_id) = changes.account_id {
        set!(account_id, account_id);
    }
    if let Sometimes::Present(notes) = changes.notes {
        set!(notes, notes);
    }
    if let Sometimes::Present(creditor_name) = changes.creditor_name {
        set!(creditor_name, creditor_name);
    }
    if let Sometimes::Present(debtor_name) = changes.debtor_name {
        set!(debtor_name, debtor_name);
    }
    if let Sometimes::Present(category_id) = changes.category_id
        && category_id != original.category_id
    {
        set!(category_id, category_id);
        set!(category_source, category_id.map(|_| CategorySource::Manual));
        set!(ai_confidence, None::<Decimal>);
        set!(categorized_by_rule_id, None::<Uuid>);
    }
    // An edit that changes nothing is no write, as `save()` of a clean model isn't.
    if edited {
        edit.await?;
    }

    let changed = written_columns(&original, &transaction, day_rewritten);
    if !changed.is_empty() {
        TransactionUpdated {
            transaction: transaction.clone(),
            changed: changed.iter().map(|column| (*column).to_owned()).collect(),
        }
        .dispatch()
        .await?;
    }

    let balance_updated = update_balance && move_balance(&original, &transaction, day_rewritten).await?;

    Ok((transaction, balance_updated))
}

/// Sets the category, or clears it, as a manual choice even when it doesn't change, which forgets
/// how it was guessed: `TransactionWriter::categorize`.
///
/// # Errors
///
/// Fails when the row can't be written.
pub async fn categorize(mut transaction: Transaction, category_id: Option<Uuid>) -> laravel::Result<Transaction> {
    let original = transaction.clone();
    let categorized = Transaction {
        category_id,
        category_source: category_id.map(|_| CategorySource::Manual),
        ai_confidence: None,
        categorized_by_rule_id: None,
        ..original.clone()
    };
    let changed = changed_columns(&original, &categorized);
    if changed.is_empty() {
        return Ok(transaction);
    }

    transaction
        .update()
        .category_id(categorized.category_id)
        .category_source(categorized.category_source)
        .ai_confidence(None::<Decimal>)
        .categorized_by_rule_id(None::<Uuid>)
        .await?;
    TransactionUpdated {
        transaction: transaction.clone(),
        changed: changed.into_iter().map(str::to_owned).collect(),
    }
    .dispatch()
    .await?;

    Ok(transaction)
}

/// [`changed_columns`], with the date among them when it was written over within its own day.
#[must_use]
pub fn written_columns(before: &Transaction, after: &Transaction, day_rewritten: bool) -> Vec<&'static str> {
    let mut changed = changed_columns(before, after);
    if day_rewritten && !changed.contains(&"transaction_date") {
        changed.retain(|column| *column != "updated_at");
        changed.extend(["transaction_date", "updated_at"]);
    }

    changed
}

/// Moves a manual account's balance off the row as it was and onto the row as it is. PHP does it
/// whenever the date attribute changed, even within its day (`day_rewritten`).
///
/// # Errors
///
/// Fails when the balances can't be read or written.
pub async fn move_balance(before: &Transaction, after: &Transaction, day_rewritten: bool) -> laravel::Result<bool> {
    let (before, after) = (BalanceContribution::from(before), BalanceContribution::from(after));
    if !day_rewritten || before != after {
        return manual_balance::reapply(&before, &after).await;
    }
    let reversed = manual_balance::reverse_deleted(&before).await?;

    Ok(manual_balance::apply_created(&after).await? || reversed)
}

/// The columns an edit wrote, by name, `updated_at` with them (`wasChanged()`).
#[must_use]
pub fn changed_columns(before: &Transaction, after: &Transaction) -> Vec<&'static str> {
    let differs = [
        ("category_id", before.category_id != after.category_id),
        ("category_source", before.category_source != after.category_source),
        ("ai_confidence", before.ai_confidence != after.ai_confidence),
        (
            "categorized_by_rule_id",
            before.categorized_by_rule_id != after.categorized_by_rule_id,
        ),
        ("description", before.description != after.description),
        (
            "source_description",
            before.source_description != after.source_description,
        ),
        ("notes", before.notes != after.notes),
        ("creditor_name", before.creditor_name != after.creditor_name),
        ("debtor_name", before.debtor_name != after.debtor_name),
        ("transaction_date", before.transaction_date != after.transaction_date),
        ("source_date", before.source_date != after.source_date),
        ("account_id", before.account_id != after.account_id),
        ("amount", before.amount != after.amount),
        (
            "ownership_percentage",
            before.ownership_percentage != after.ownership_percentage,
        ),
        ("currency_code", before.currency_code != after.currency_code),
    ];
    let mut changed: Vec<&'static str> = differs
        .into_iter()
        .filter_map(|(column, differs)| differs.then_some(column))
        .collect();
    if !changed.is_empty() {
        changed.push("updated_at");
    }

    changed
}

/// Soft-deletes the transaction, taking it back off a manual account's balance when asked: what
/// `TransactionWriter::delete` does. Returns whether a balance moved. A part of a split is the
/// caller's to refuse.
///
/// # Errors
///
/// Fails when the balances or the row can't be written.
pub async fn delete(mut transaction: Transaction, update_balance: bool) -> laravel::Result<bool> {
    let balance_updated =
        update_balance && manual_balance::reverse_deleted(&BalanceContribution::from(&transaction)).await?;

    let deleted_at = laravel::now().timestamp();
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .deleted_at(deleted_at)
        .await?;
    transaction.deleted_at = Some(deleted_at);
    TransactionDeleted { transaction }.dispatch().await?;

    Ok(balance_updated)
}

/// Makes `label_ids` the transaction's only labels, then re-derives the budgets tracking it by
/// label, silently: relabelling isn't new spending (`TransactionLabeler::replace`). The labels
/// arrive checked to be the caller's and assignable.
///
/// # Errors
///
/// Fails when the links can't be written or the job can't be queued.
pub async fn replace_labels(transaction: &Transaction, label_ids: Vec<Uuid>) -> laravel::Result<()> {
    transaction.sync_labels(label_ids).await?;

    reassign_budgets(transaction).await
}

/// Links the labels of `add` that aren't `carried` already and drops those of `remove`, leaving the others,
/// then as [`replace_labels`]: `TransactionLabeler::change`.
///
/// # Errors
///
/// Fails when the links can't be written or the job can't be queued.
pub async fn change_labels(
    transaction: &Transaction,
    carried: &[Uuid],
    mut add: Vec<Uuid>,
    remove: Vec<Uuid>,
) -> laravel::Result<()> {
    add.retain(|id| !carried.contains(id));
    transaction.attach_labels(add).await?;
    if !remove.is_empty() {
        transaction.labels().detach(remove).await?;
    }

    reassign_budgets(transaction).await
}

async fn reassign_budgets(transaction: &Transaction) -> laravel::Result<()> {
    ReassignTransactionsToBudgets {
        transaction_ids: vec![transaction.id],
        notify: false,
    }
    .dispatch()
    .await?;

    Ok(())
}
