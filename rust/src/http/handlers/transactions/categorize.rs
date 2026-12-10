//! `TransactionController::categorize`: the page that walks the user through the transactions
//! still without a category.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::Value;

use super::Lists;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction, User};

// @parity route:GET /transactions/categorize
// @parity inertia:transactions/categorize
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let lists = Lists::of(&user).await?;
    let transactions = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::category_id.is_null() & Transaction::not_deleted())
        .with((
            Transaction::account.with((Account::bank, Account::real_estate_detail)),
            Transaction::labels,
        ))
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .get()
        .await?;
    let transactions: Vec<Value> = transactions
        .iter()
        .map(|transaction| {
            let mut row = serde_json::to_value(transaction)?;
            if let Some(account) = row.get_mut("account").and_then(Value::as_object_mut) {
                account.remove("real_estate_detail");
            }
            Ok(row)
        })
        .collect::<laravel::Result<_>>()?;

    Ok(inertia::render(
        "transactions/categorize",
        props! {
            categories => lists.categories,
            accounts => lists.accounts,
            banks => lists.banks,
            labels => lists.labels,
            transactions => transactions,
        },
    ))
}
