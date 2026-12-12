//! `App\Services\OnboardingSummaryService`: what the user has to show for the onboarding. The
//! target step and the closing screen are both written from it, and neither may invent anything:
//! the target is built on real spending, and the closing screen lists what exists.

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Budget, Transaction, User};
use crate::services::onboarding_reveal;

/// What the closing screens report (`for`): the accounts, the ledger, the rules that filed part of
/// it, the month the reveal was written about, and the target with the limit it became.
///
/// # Errors
///
/// Fails when the database or the exchange rates can't be read.
pub async fn summary(user: &User) -> laravel::Result<Value> {
    let accounts = user.accounts().get().await?;
    let account_ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let ledger = ledger(user, &account_ids).await?;
    let spending = onboarding_reveal::spending(user).await?;
    let target = target(user);
    // Only the rules that filed at least one movement: one that never matched has filed nothing.
    let rules: Option<i64> = db::table("transactions")
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::categorized_by_rule_id.is_not_null(),
        )
        .value(db::raw!("count(distinct categorized_by_rule_id)"))
        .await?;
    let spending_limit = match target {
        Some(_) => spending_limit(user).await?,
        None => None,
    };

    Ok(json!({
        "currency_code": user.currency_code,
        "accounts": accounts.len(),
        "connected_accounts": accounts.iter().filter(|account| account.banking_connection_id.is_some()).count(),
        "transactions": ledger["transactions"],
        "months": ledger["months"],
        "rules": rules.unwrap_or(0),
        "monthly_spending": spending.as_ref().map(|spending| spending["spent"].clone()),
        // A month made only of the figures the user typed in, which the closing steps call theirs.
        "spending_is_estimate": spending.as_ref().is_some_and(|spending| spending["is_estimate"] == true),
        "target": target,
        "spending_limit": spending_limit,
    }))
}

/// The budget that absorbs everything no other one claims, which a target becomes (`catchAll`):
/// the oldest live one, so a second catch-all made by hand never swaps in.
///
/// # Errors
///
/// Fails when the budgets can't be read.
pub async fn catch_all(user: &User) -> laravel::Result<Option<Budget>> {
    Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::active() & Budget::is_catch_all.eq(true))
        .order_by(Budget::created_at)
        .first()
        .await
}

/// What the catch-all allows in its period in progress, read off the budget so the closing screen
/// reports the number the app will warn against.
async fn spending_limit(user: &User) -> laravel::Result<Option<i64>> {
    let Some(mut budget) = catch_all(user).await? else {
        return Ok(None);
    };

    Ok(budget.current_period().await?.map(|period| period.allocated_amount))
}

/// The monthly target the user chose, read back from the answers rather than the budget's limit,
/// which moves with the ledger. Only an integer, as PHP's `is_int()`.
fn target(user: &User) -> Option<i64> {
    user.onboarding_answers.as_ref()?.get("target")?.as_i64()
}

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
