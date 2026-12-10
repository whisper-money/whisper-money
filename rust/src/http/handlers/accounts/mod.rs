//! `App\Http\Controllers\AccountController`: the accounts page and what it changes in place (the
//! order, the dashboard visibility and the archive).
//!
//! `show` (`GET /accounts/{account}`, the account's own page) isn't ported yet.

pub mod archive;
pub mod credit_card_detail;
pub mod loan_detail;
pub mod order;
pub mod real_estate_detail;
pub mod visibility;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::enums::AccountType;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, User};
use crate::services::account_metrics;
use crate::services::credit_cards::CreditCardStatements;

/// The live accounts in the order the user gave them, the archived ones apart so they can be
/// brought back, and, deferred, each account's metrics and what is in use of each credit card,
/// which it shows instead of a balance.
// @parity route:GET /accounts
// @parity inertia:Accounts/Index
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_archived() & Account::not_deleted())
        .with((Account::bank, Account::real_estate_detail))
        .order_by(Account::position)
        .order_by(Account::name)
        .get()
        .await?;

    let archived_accounts = archived_accounts(&user).await?;
    // The real estate detail is only loaded for `linked_loan_account_id`: PHP hides the relation.
    let listed: Vec<Value> = accounts
        .iter()
        .map(|account| {
            let mut listed = serde_json::to_value(account)?;
            if let Some(fields) = listed.as_object_mut() {
                fields.remove("real_estate_detail");
            }
            Ok(listed)
        })
        .collect::<laravel::Result<_>>()?;
    let currency = user.currency_code.clone();
    let today = user.local_today();
    let cards: Vec<Account> = accounts
        .iter()
        .filter(|account| account.r#type == AccountType::CreditCard)
        .cloned()
        .collect();

    Ok(inertia::render(
        "Accounts/Index",
        props! {
            accounts => listed,
            archivedAccounts => archived_accounts,
            accountMetrics => inertia::defer(async move || {
                account_metrics::for_accounts(&currency, &accounts, today).await
            }),
            creditCardUsage => inertia::defer(async move || {
                CreditCardStatements::default().usage_by_account(&cards, &user).await
            }),
        },
    ))
}

/// The most recently archived first, with only what the list shows of them.
async fn archived_accounts(user: &User) -> laravel::Result<Vec<Value>> {
    let archived = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::archived() & Account::not_deleted())
        .with(Account::bank)
        .order_by(Account::archived_at.desc())
        .order_by(Account::name)
        .get()
        .await?;

    archived
        .into_iter()
        .map(|account| {
            let serialized = serde_json::to_value(&account)?;
            Ok(json!({
                "id": serialized["id"],
                "name": serialized["name"],
                "type": serialized["type"],
                "currency_code": serialized["currency_code"],
                "archived_at": serialized["archived_at"],
                "bank": serialized["bank"],
            }))
        })
        .collect()
}

/// Whether the signed-in user owns the account the route names.
pub(super) async fn owns_routed_account(request: &Request) -> laravel::Result<bool> {
    let account: Account = request.model("account").await?;
    let user: Option<crate::models::User> = request.user().await?;

    Ok(user.is_some_and(|user| user.id == account.user_id))
}

/// The account's own page: `route('accounts.show', $account)`.
fn show_url(account: &Account) -> String {
    laravel::url::to(&format!("/accounts/{}", account.id))
}

/// `to_route('accounts.show', $account)`.
fn to_show(account: &Account) -> Redirect {
    Redirect::to(show_url(account))
}
