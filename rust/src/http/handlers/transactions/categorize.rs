//! `TransactionController::categorize`: the page that walks the user through the transactions
//! still without a category.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::Value;

use super::{Lists, without_account_detail};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction, User};

// @parity route:GET /transactions/categorize
// @parity inertia:transactions/categorize
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let lists = Lists::of(&user).await?;
    let transactions = uncategorized(&user).await?;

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

/// The user's transactions still without a category, newest first, each with its account (and the
/// account's bank) and labels: what the categorize page and the onboarding's categorize step list.
pub(crate) async fn uncategorized(user: &User) -> laravel::Result<Vec<Value>> {
    let mut transactions = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::category_id.is_null() & Transaction::not_deleted())
        .with(Transaction::account.with((Account::bank, Account::real_estate_detail)))
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .get()
        .await?;
    Transaction::load_labels(&mut transactions).await?;

    transactions
        .iter()
        .map(|transaction| {
            let mut row = serde_json::to_value(transaction)?;
            if let Some(fields) = row.as_object_mut() {
                without_account_detail(fields);
            }
            Ok(row)
        })
        .collect()
}
