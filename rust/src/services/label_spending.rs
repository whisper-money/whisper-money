//! The labels the user spent the most on over a period, each against the period before, for the
//! dashboard's top labels card ([`top_for_period`]) and the public API ([`compared_for_period`]).

use std::collections::HashMap;

use laravel::db::{self, FromRow, col};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::enums::CategoryType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Label, Transaction, User};
use crate::services::cashflow_aggregate;
use crate::services::period::Period;

/// How many labels the card ranks.
const LIMIT: usize = 10;

#[derive(FromRow)]
struct LabelKey {
    label_id: Uuid,
}

/// The labels spent on most during the period, biggest first, each with the same figure for the
/// period before and what every label spent on adds up to. Empty when nothing labelled was spent.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn top_for_period(user: &User, period: Period) -> laravel::Result<Vec<Value>> {
    compared_for_period(user, period, Some(LIMIT)).await
}

/// Every label spent on during the period, or the `limit` biggest, biggest first, each with the
/// same figure for the period before and what every label spent on adds up to.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn compared_for_period(user: &User, period: Period, limit: Option<usize>) -> laravel::Result<Vec<Value>> {
    let current = for_period(user, period).await?;
    let labels = live_labels(&current).await?;
    let mut current: Vec<(&Label, i64)> = current
        .iter()
        .filter_map(|(id, amount)| Some((labels.get(id)?, *amount)))
        .collect();
    if current.is_empty() {
        return Ok(Vec::new());
    }

    let previous = for_period(user, period.previous()).await?;
    let total: i64 = current.iter().map(|(_, amount)| amount).sum();
    current.sort_by_key(|(_, amount)| std::cmp::Reverse(*amount));

    Ok(current
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|(label, amount)| {
            let previous_amount = previous
                .iter()
                .find(|(id, _)| *id == label.id)
                .map_or(0, |(_, amount)| *amount);
            json!({
                "id": label.id,
                "name": label.name,
                "color": label.color,
                "amount": amount,
                "previous_amount": previous_amount,
                "total_amount": total,
            })
        })
        .collect())
}

/// Expense spending per label over the period, as positive amounts: in the user's currency,
/// ownership weighted, archived activity left out. A transaction counts towards every label it
/// carries, a deleted one or a savings goal's too: see [`live_labels`]. Joining `labels` here can
/// make `MySQL` start from them and read every labelled transaction, whoever's and whatever the period.
async fn for_period(user: &User, period: Period) -> laravel::Result<Vec<(Uuid, i64)>> {
    let expense_side = col("categories.type").eq(CategoryType::Expense)
        | (Transaction::category_id.is_null() & Transaction::amount.lt(0));

    let query = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .join(
            "label_transaction",
            col("label_transaction.transaction_id").eq(col("transactions.id")),
        )
        .left_join(
            "categories",
            col("categories.id").eq(col("transactions.category_id")) & col("categories.deleted_at").is_null(),
        )
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & period.transactions()
                & Transaction::without_archived_account_activity()
                & expense_side,
        )
        .select(["label_transaction.label_id"])
        .group_by(["label_transaction.label_id"]);

    let mut spent: Vec<(Uuid, i64)> = Vec::new();
    for sum in cashflow_aggregate::converted_sums::<LabelKey>(query, &user.currency_code).await? {
        match spent.iter_mut().find(|(id, _)| *id == sum.key.label_id) {
            Some((_, amount)) => *amount -= sum.amount,
            None => spent.push((sum.key.label_id, -sum.amount)),
        }
    }
    spent.retain(|(_, amount)| *amount > 0);

    Ok(spent)
}

/// The labels among those spent on that the user manages and hasn't deleted, by id.
async fn live_labels(spent: &[(Uuid, i64)]) -> laravel::Result<HashMap<Uuid, Label>> {
    if spent.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(Label::query()
        .filter(Label::id.is_in(spent.iter().map(|(id, _)| *id)) & Label::user_managed() & Label::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|label| (label.id, label))
        .collect())
}
