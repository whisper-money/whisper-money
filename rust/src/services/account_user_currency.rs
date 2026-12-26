//! `App\Services\AccountUserCurrencyService`: the currency a user's totals are shown in follows
//! their accounts, and an imported account always gets a currency amounts can be converted from.

use crate::config::subscriptions::Subscriptions;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, User};

/// The currency to store for a bank-imported account: the one the provider reported, else the
/// user's, else the app's default (`cashier.currency`). `XXX` (ISO 4217's "no currency") and a
/// blank code count as none: `resolveImportedCurrency()`.
///
/// # Errors
///
/// Fails when a test's override of `cashier.currency` doesn't deserialize.
pub async fn resolve_imported_currency(reported: Option<&str>, user: &User) -> laravel::Result<String> {
    let candidate = [reported, Some(user.currency_code.as_str())]
        .into_iter()
        .flatten()
        .map(|code| code.trim().to_uppercase())
        .find(|code| !code.is_empty() && code != "XXX");

    match candidate {
        Some(code) => Ok(code),
        None => Ok(Subscriptions::current().await?.currency.to_uppercase()),
    }
}

/// The user's first account sets the currency their totals are shown in:
/// `syncFromFirstAccount()`.
///
/// # Errors
///
/// Fails when the accounts can't be counted or the user can't be saved.
pub async fn sync_from_first_account(user: &User, account: &Account) -> laravel::Result<()> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .count()
        .await?;
    let currency_code = account.currency_code.to_uppercase();
    if accounts != 1 || user.currency_code == currency_code {
        return Ok(());
    }

    User::query()
        .filter(User::id.eq(user.id))
        .update()
        .currency_code(currency_code)
        .await?;

    Ok(())
}
