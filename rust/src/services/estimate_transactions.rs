//! `App\Services\Transactions\EstimateTransactions`: transactions a user typed in as a rough
//! monthly figure ("rent is about €900") rather than read from a file or a bank. They are ordinary
//! transactions, told apart only by the "Estimate" label they carry, which is found by its source
//! rather than its name so renaming it keeps it working.

use std::collections::HashMap;

use laravel::db::{self, Condition};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use laravel::validation::invalid;

use crate::enums::{CategorySource, LabelSource, QuickExpense, TransactionSource};
use crate::events::{TransactionCreated, TransactionDeleted};
use crate::http::handlers::translate;
use crate::locale::Translations;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, Category, Label, Transaction, User};
use crate::support::dates::year_month;

/// The label's name, as an English source string to translate.
const LABEL: &str = "Estimate";

/// Its name when the user already has a label called "Estimate" of their own.
const FALLBACK_LABEL: &str = "Onboarding estimate";

/// Stores each expense as one outgoing transaction on the first day of last month, in the user's
/// own calendar, so the month reads as a whole month spent. Saving again replaces the estimates
/// already on that account for that month: a second go at the screen is the user's latest answer,
/// not more spending. Nothing moves the account's balance.
///
/// `amounts` are positive, in the account currency's minor units.
///
/// # Errors
///
/// Fails when a row can't be read or written.
pub async fn record(
    user: &User,
    account: &Account,
    amounts: &[(QuickExpense, i64)],
    language: &str,
) -> laravel::Result<Vec<Transaction>> {
    let month = first_of_last_month(user.local_today())?;
    let lines = Translations::of(user.locale.as_deref().unwrap_or(language));

    db::transaction(async |_| {
        for estimate in in_month(account, month).await? {
            delete(estimate).await?;
        }

        let label = label_for(user, account, &lines).await?;
        if label.archived_at.is_some() {
            // `ArchivedLabelGuard::ensureAssignable()`: an archived label is never added anew.
            invalid!(label_ids => translate("The label “:name” is archived, so it cannot be added. Unarchive it first to use it again.")
                .replace(":name", &label.name));
        }
        let categories = categories_for(user, account).await?;

        let mut created = Vec::with_capacity(amounts.len());
        for (expense, amount) in amounts {
            let category_id = expense
                .category_names()
                .iter()
                .find_map(|name| categories.get(*name).copied());
            created.push(
                create(
                    user,
                    account,
                    &lines.get(expense.description()),
                    month,
                    -amount,
                    category_id,
                    label.id,
                )
                .await?,
            );
        }

        Ok(created)
    })
    .await
}

/// The `Y-m` month of each of the user's estimates dated from `since` on, keyed by transaction id
/// (`monthsById`): which months the user typed in, and which rows of them are estimates.
///
/// # Errors
///
/// Fails when the rows can't be read.
pub async fn months_by_id(user: &User, since: Date) -> laravel::Result<HashMap<Uuid, String>> {
    let estimates = Transaction::query()
        .filter(
            Transaction::estimates()
                & Transaction::not_deleted()
                & Transaction::user_id.eq(user.id)
                & Transaction::transaction_date.ge(since),
        )
        .get()
        .await?;

    Ok(estimates
        .into_iter()
        .map(|estimate| (estimate.id, year_month(estimate.transaction_date)))
        .collect())
}

/// `subMonthNoOverflow()` of the month's first day: always the 1st, so never an overflow.
fn first_of_last_month(today: Date) -> laravel::Result<Date> {
    Ok(today.first_of_month().checked_sub(1.month())?)
}

/// The estimates already on an account in the month starting on `month`.
async fn in_month(account: &Account, month: Date) -> laravel::Result<Vec<Transaction>> {
    Transaction::query()
        .filter(
            Transaction::estimates()
                & Transaction::not_deleted()
                & Transaction::account_id.eq(account.id)
                & Transaction::transaction_date.between(month, month.last_of_month()),
        )
        .order_by(Transaction::transaction_date)
        .get()
        .await
}

/// `TransactionWriter::create()` without a balance update: the account's currency, a manual
/// category when there is one, and the label.
async fn create(
    user: &User,
    account: &Account,
    description: &str,
    date: Date,
    amount: i64,
    category_id: Option<Uuid>,
    label_id: Uuid,
) -> laravel::Result<Transaction> {
    let transaction = Transaction::create()
        .user_id(user.id)
        .space_id(account.space_id)
        .account_id(account.id)
        .category_id(category_id)
        .category_source(category_id.map(|_| CategorySource::Manual))
        .description(description.to_owned())
        .transaction_date(date)
        .amount(amount)
        .currency_code(account.currency_code.clone())
        .source(TransactionSource::ManuallyCreated)
        .await?;

    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;
    transaction.sync_labels([label_id]).await?;

    Ok(transaction)
}

/// `TransactionWriter::delete()` without a balance update: a soft delete.
async fn delete(mut transaction: Transaction) -> laravel::Result<()> {
    let deleted_at = laravel::now().timestamp();
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .deleted_at(deleted_at)
        .await?;
    transaction.deleted_at = Some(deleted_at);

    TransactionDeleted { transaction }.dispatch().await
}

/// `scopeForSpace` with the account's space, which PHP's `where` turns into `IS NULL` when the
/// account has none.
fn in_space<M: BelongsToSpace>(space_id: Option<Uuid>) -> Condition {
    space_id.map_or_else(|| M::SPACE_ID.is_null(), M::for_space)
}

/// The user's "Estimate" label in the account's space, created the first time it is needed.
async fn label_for(user: &User, account: &Account, lines: &Translations) -> laravel::Result<Label> {
    let existing = Label::query()
        .filter(
            Label::user_id.eq(user.id)
                & Label::not_deleted()
                & in_space::<Label>(account.space_id)
                & Label::source.eq(LabelSource::Estimate),
        )
        .first()
        .await?;
    if let Some(label) = existing {
        return Ok(label);
    }

    Label::create()
        .user_id(user.id)
        .space_id(account.space_id)
        .name(free_label_name(user, lines).await?)
        .color("amber")
        .source(LabelSource::Estimate)
        .await
}

/// "Estimate", unless the user already has a label of their own by that name: names are unique
/// per user, and theirs is not ours to take over.
async fn free_label_name(user: &User, lines: &Translations) -> laravel::Result<String> {
    let name = lines.get(LABEL);
    let taken = Label::query()
        .filter(Label::user_id.eq(user.id) & Label::not_deleted() & Label::name.eq(name.clone()))
        .exists()
        .await?;

    Ok(if taken { lines.get(FALLBACK_LABEL) } else { name })
}

/// The user's default categories an expense can be filed under, id by name. A renamed or deleted
/// one is simply missing: the estimate still counts, it is just left to categorize.
async fn categories_for(user: &User, account: &Account) -> laravel::Result<HashMap<String, Uuid>> {
    let categories = Category::query()
        .filter(
            Category::user_id.eq(user.id)
                & Category::not_deleted()
                & in_space::<Category>(account.space_id)
                & Category::name.is_in(QuickExpense::all_category_names()),
        )
        .get()
        .await?;

    // `pluck('id', 'name')`: the last row of a name wins.
    Ok(categories
        .into_iter()
        .map(|category| (category.name, category.id))
        .collect())
}
