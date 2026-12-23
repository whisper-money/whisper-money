//! `App\Services\LabelSpendingService`: the labels the user spent the most on over a period, each
//! against the period before, for the dashboard's top labels card (`topForPeriod`) and the public
//! API (`comparedForPeriod`).

use laravel::db::{self, AssertSqlSafe, FromRow, col};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::enums::{CategoryType, LabelSource};
use crate::models::Transaction;
use crate::models::concerns::SoftDeletes;
use crate::services::period::Period;
use crate::support::ownership_share::OWNED_AMOUNT_SQL;

/// How many labels the card ranks.
const LIMIT: usize = 10;

#[derive(FromRow)]
struct LabelSpending {
    id: Uuid,
    name: String,
    color: String,
    total_amount: i64,
}

/// The labels spent on most during the period, biggest first, each with the same figure for the
/// period before and what every label spent on adds up to. Empty when nothing labelled was spent.
///
/// # Errors
///
/// Fails when the rows can't be read.
pub async fn top_for_period(user_id: Uuid, period: Period) -> laravel::Result<Vec<Value>> {
    compared_for_period(user_id, period, Some(LIMIT)).await
}

/// Every label spent on during the period, or the `limit` biggest, biggest first, each with the
/// same figure for the period before and what every label spent on adds up to
/// (`comparedForPeriod`).
///
/// # Errors
///
/// Fails when the rows can't be read.
pub async fn compared_for_period(user_id: Uuid, period: Period, limit: Option<usize>) -> laravel::Result<Vec<Value>> {
    let mut current = for_period(user_id, period).await?;
    if current.is_empty() {
        return Ok(Vec::new());
    }

    let previous = for_period(user_id, period.previous()).await?;
    let total: i64 = current.iter().map(|label| label.total_amount).sum();
    current.sort_by_key(|label| std::cmp::Reverse(label.total_amount));

    Ok(current
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|label| {
            let previous_amount = previous
                .iter()
                .find(|earlier| earlier.id == label.id)
                .map_or(0, |earlier| earlier.total_amount);
            json!({
                "id": label.id,
                "name": label.name,
                "color": label.color,
                "amount": label.total_amount,
                "previous_amount": previous_amount,
                "total_amount": total,
            })
        })
        .collect())
}

/// Expense spending per label over the period (`forPeriod`), as positive amounts: ownership
/// weighted, archived activity left out, unconverted, savings goal labels skipped. A transaction
/// counts towards every label it carries.
async fn for_period(user_id: Uuid, period: Period) -> laravel::Result<Vec<LabelSpending>> {
    let sources = [LabelSource::User, LabelSource::Estimate];
    let expense_side = col("categories.type").eq(CategoryType::Expense)
        | (Transaction::category_id.is_null() & Transaction::amount.lt(0));

    let mut labels = db::table("transactions")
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
            Transaction::user_id.eq(user_id)
                & Transaction::not_deleted()
                & Transaction::transaction_date.between(period.from.date(), period.to.date())
                & Transaction::without_archived_account_activity()
                & expense_side,
        )
        .select((
            "labels.id",
            "labels.name",
            "labels.color",
            db::raw!(AssertSqlSafe(format!("cast(-sum({OWNED_AMOUNT_SQL}) as signed)"))).alias("total_amount"),
        ))
        .group_by(["labels.id", "labels.name", "labels.color"])
        .get::<LabelSpending>()
        .await?;
    labels.retain(|label| label.total_amount > 0);

    Ok(labels)
}
