//! The past the forecast learns from. A user's own transactions in one space, as they count towards
//! totals (an archived account stops on the day it was archived), oldest first, with their category
//! and account loaded. A split original is soft-deleted, so only its parts are read.

use std::collections::HashMap;

use laravel::db::{self, Condition, col};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Category, ForecastExcludedTransaction, ForecastItem, ForecastMatch, Transaction};
use crate::services::category_spending::CategoryTree;
use crate::services::forecast::suggestions::fingerprint_of;

/// The space's transactions between `from` and `to`, of `account_ids` or of every account.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn transactions(
    user_id: Uuid,
    space_id: Uuid,
    from: Date,
    to: Date,
    account_ids: Option<&[Uuid]>,
) -> laravel::Result<Vec<Transaction>> {
    let mut condition = counting(user_id, space_id, Some(from), to);
    if let Some(ids) = account_ids {
        condition &= Transaction::account_id.is_in(ids.to_vec());
    }

    read(condition).await
}

/// Like [`transactions`], leaving out what already paid a forecast line or the user marked a
/// one-off.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn unplanned_transactions(
    user_id: Uuid,
    space_id: Uuid,
    from: Date,
    to: Date,
) -> laravel::Result<Vec<Transaction>> {
    let matched = ForecastMatch::query().filter(col("forecast_matches.transaction_id").eq(col("transactions.id")));
    let excluded = ForecastExcludedTransaction::query()
        .filter(col("forecast_excluded_transactions.transaction_id").eq(col("transactions.id")));

    read(counting(user_id, space_id, Some(from), to) & !db::exists(matched) & !db::exists(excluded)).await
}

/// Like [`transactions`], leaving out what the category estimates must not count: what paid a line
/// the forecast still projects and what the user marked a one-off.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn estimable_transactions(
    user_id: Uuid,
    space_id: Uuid,
    from: Date,
    to: Date,
) -> laravel::Result<Vec<Transaction>> {
    let projected_match = ForecastMatch::query().filter(
        col("forecast_matches.transaction_id").eq(col("transactions.id"))
            & ForecastMatch::forecast_item.exists_where(
                ForecastItem::user_id.eq(user_id) & ForecastItem::not_deleted() & ForecastItem::projecting(),
            ),
    );
    let excluded = ForecastExcludedTransaction::query()
        .filter(col("forecast_excluded_transactions.transaction_id").eq(col("transactions.id")));

    read(counting(user_id, space_id, Some(from), to) & !db::exists(projected_match) & !db::exists(excluded)).await
}

/// The payments until `to`, however old, of each concept: an account and a fingerprint. Only the
/// rows with a concept's longest word are read, not the whole history.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn payments_of_concepts(
    user_id: Uuid,
    space_id: Uuid,
    to: Date,
    concepts: &[(Uuid, &str)],
) -> laravel::Result<Vec<Transaction>> {
    let Some(with_the_word) = concepts
        .iter()
        .map(|(account_id, fingerprint)| {
            let word = fingerprint.split(' ').max_by_key(|word| word.len()).unwrap_or_default();
            let pattern = format!("%{word}%");
            Transaction::account_id.eq(*account_id)
                & (Transaction::description.like(pattern.clone())
                    | Transaction::source_description.like(pattern.clone())
                    | Transaction::creditor_name.like(pattern))
        })
        .reduce(|one, other| one | other)
    else {
        return Ok(Vec::new());
    };
    let mut payments = read(counting(user_id, space_id, None, to) & Transaction::amount.lt(0) & with_the_word).await?;
    payments.retain(|payment| concepts.contains(&(payment.account_id, fingerprint_of(payment).as_str())));

    Ok(payments)
}

/// The user's transactions in the space between `from` and `to` that count towards totals.
fn counting(user_id: Uuid, space_id: Uuid, from: Option<Date>, to: Date) -> Condition {
    Transaction::user_id.eq(user_id)
        & Transaction::for_space(space_id)
        & Transaction::not_deleted()
        & Transaction::transaction_date_within(from, Some(to))
        & Transaction::account.exists_where(Transaction::without_archived_account_activity())
}

async fn read(condition: Condition) -> laravel::Result<Vec<Transaction>> {
    Transaction::query()
        .filter(condition)
        .with(Transaction::category)
        .with(Transaction::account)
        .order_by(Transaction::transaction_date)
        .order_by(Transaction::id)
        .get()
        .await
}

/// The date of each account's first transaction of the user, whatever the space; accounts without
/// any are left out. Deleted transactions don't count.
///
/// # Errors
///
/// Fails when the dates can't be read.
pub async fn first_transaction_dates(user_id: Uuid, account_ids: &[Uuid]) -> laravel::Result<HashMap<Uuid, Date>> {
    let rows: Vec<(Uuid, Option<Date>)> = db::table("transactions")
        .filter(
            col("user_id").eq(user_id) & col("account_id").is_in(account_ids.to_vec()) & col("deleted_at").is_null(),
        )
        .group_by(["account_id"])
        .select((col("account_id"), db::raw!("min(transaction_date)")))
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .filter_map(|(account_id, first)| first.map(|first| (account_id, first)))
        .collect())
}

/// Each of the user's live categories pointing at its top-level ancestor, a top-level category at
/// itself. The walk up stops at a deleted ancestor, which is then the top.
///
/// # Errors
///
/// Fails when the categories can't be read.
pub async fn parent_categories(user_id: Uuid) -> laravel::Result<HashMap<Uuid, Uuid>> {
    let tree = CategoryTree::of(user_id).await?;

    Ok(tree.ids().map(|id| (id, tree.root_of(id))).collect())
}

/// The names of the live categories among `ids`, of `owner`'s only when one is given.
///
/// # Errors
///
/// Fails when the categories can't be read.
pub async fn category_names(ids: Vec<Uuid>, owner: Option<Uuid>) -> laravel::Result<HashMap<Uuid, String>> {
    let mut condition = Category::id.is_in(ids) & Category::not_deleted();
    if let Some(owner) = owner {
        condition &= Category::user_id.eq(owner);
    }

    Ok(Category::query()
        .filter(condition)
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, category.name))
        .collect())
}
