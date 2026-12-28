//! `App\Services\LabelSpendingService`: the labels the user spent the most on over a period, each
//! against the period before, for the dashboard's top labels card (`topForPeriod`) and the public
//! API (`comparedForPeriod`).

use laravel::db::{self, FromRow, col};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::enums::{CategoryType, LabelSource};
use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};
use crate::services::cashflow_aggregate;
use crate::services::period::Period;

/// How many labels the card ranks.
const LIMIT: usize = 10;

#[derive(FromRow)]
struct SpentLabel {
    id: Uuid,
    name: String,
    color: String,
}

struct LabelSpending {
    label: SpentLabel,
    total_amount: i64,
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
/// same figure for the period before and what every label spent on adds up to
/// (`comparedForPeriod`).
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn compared_for_period(user: &User, period: Period, limit: Option<usize>) -> laravel::Result<Vec<Value>> {
    let mut current = for_period(user, period).await?;
    if current.is_empty() {
        return Ok(Vec::new());
    }

    let previous = for_period(user, period.previous()).await?;
    let total: i64 = current.iter().map(|label| label.total_amount).sum();
    current.sort_by_key(|label| std::cmp::Reverse(label.total_amount));

    Ok(current
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|LabelSpending { label, total_amount }| {
            let previous_amount = previous
                .iter()
                .find(|earlier| earlier.label.id == label.id)
                .map_or(0, |earlier| earlier.total_amount);
            json!({
                "id": label.id,
                "name": label.name,
                "color": label.color,
                "amount": total_amount,
                "previous_amount": previous_amount,
                "total_amount": total,
            })
        })
        .collect())
}

/// Expense spending per label over the period (`forPeriod`), as positive amounts: in the user's
/// currency, ownership weighted, archived activity left out, savings goal labels skipped. A
/// transaction counts towards every label it carries.
async fn for_period(user: &User, period: Period) -> laravel::Result<Vec<LabelSpending>> {
    let sources = [LabelSource::User, LabelSource::Estimate];
    let expense_side = col("categories.type").eq(CategoryType::Expense)
        | (Transaction::category_id.is_null() & Transaction::amount.lt(0));

    let query = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .join(
            "label_transaction",
            col("label_transaction.transaction_id").eq(col("transactions.id")),
        )
        .join(
            "labels",
            col("labels.id").eq(col("label_transaction.label_id"))
                & col("labels.source").is_in(sources)
                & col("labels.deleted_at").is_null(),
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
        .select(["labels.id", "labels.name", "labels.color"])
        .group_by(["labels.id", "labels.name", "labels.color"]);

    let mut labels: Vec<LabelSpending> = Vec::new();
    for sum in cashflow_aggregate::converted_sums::<SpentLabel>(query, &user.currency_code).await? {
        match labels.iter_mut().find(|spent| spent.label.id == sum.key.id) {
            Some(spent) => spent.total_amount -= sum.amount,
            None => labels.push(LabelSpending {
                label: sum.key,
                total_amount: -sum.amount,
            }),
        }
    }
    labels.retain(|spent| spent.total_amount > 0);

    Ok(labels)
}
