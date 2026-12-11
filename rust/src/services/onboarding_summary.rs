//! `App\Services\OnboardingSummaryService`: what the user has to show for the onboarding.
//!
//! Partial: only [`ledger`] is ported, for the syncing step; `for`, `spending` and `catchAll` (the
//! summary and the target step) come with B12b.

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};

/// How much of a set of accounts' history is in: `OnboardingSummaryService::ledger()`. Merchants
/// are counted off `creditor_name`, the one column that names a counterparty, and the months are
/// inclusive: a January-to-January import covers one month.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn ledger(user: &User, account_ids: &[Uuid]) -> laravel::Result<Value> {
    let empty = json!({
        "transactions": 0,
        "merchants": 0,
        "accounts": account_ids.len(),
        "months": 0,
        "first_date": null,
        "last_date": null,
    });
    if account_ids.is_empty() {
        return Ok(empty);
    }

    let totals = db::table("transactions")
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::account_id.is_in(account_ids.iter().copied())
                & Transaction::not_deleted(),
        )
        .select((
            db::raw!("count(*)").alias("transactions"),
            db::raw!("count(distinct creditor_name)").alias("merchants"),
            db::raw!("min(transaction_date)").alias("first_date"),
            db::raw!("max(transaction_date)").alias("last_date"),
        ))
        .first::<LedgerTotals>()
        .await?;
    let Some(LedgerTotals {
        transactions,
        merchants,
        first_date: Some(first),
        last_date: Some(last),
    }) = totals.filter(|totals| totals.transactions > 0)
    else {
        return Ok(empty);
    };
    let (first, last) = (first.first_of_month(), last.first_of_month());

    Ok(json!({
        "transactions": transactions,
        "merchants": merchants,
        "accounts": account_ids.len(),
        "months": months_between(first, last) + 1,
        "first_date": day(first),
        "last_date": day(last),
    }))
}

#[derive(FromRow)]
struct LedgerTotals {
    transactions: i64,
    merchants: i64,
    first_date: Option<Date>,
    last_date: Option<Date>,
}

fn months_between(first: Date, last: Date) -> i64 {
    i64::from(last.year() - first.year()) * 12 + i64::from(last.month()) - i64::from(first.month())
}

fn day(date: Date) -> String {
    date.strftime("%Y-%m-%d").to_string()
}
