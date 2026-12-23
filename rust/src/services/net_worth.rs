//! `App\Services\NetWorthCalculator` and `App\Services\NetWorthAnalyticsService`: the user's net
//! worth on a day, in their currency, and every account's balance over a period.
//!
//! `report()` is the public API's net worth.

use laravel::db::Condition;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime};
use serde_json::{Value, json};

use crate::enums::AccountType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, User, UserSetting};
use crate::services::account_metrics;
use crate::services::balance_lookup::BalanceLookup;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::period::Period;
use crate::support::dates::utc;

/// The account types the user keeps out of their net worth: loans and real estate unless they
/// opted them in. A user without a settings row is a new one, so both stay out (`excludedTypesFor`).
///
/// # Errors
///
/// Fails when the settings can't be read.
pub async fn excluded_types_for(user: &User) -> laravel::Result<Vec<AccountType>> {
    let setting = UserSetting::query()
        .filter(UserSetting::user_id.eq(user.id))
        .first()
        .await?;

    Ok(excluded_types(setting.as_ref()))
}

fn excluded_types(setting: Option<&UserSetting>) -> Vec<AccountType> {
    let includes = |preference: fn(&UserSetting) -> bool| setting.is_some_and(preference);

    [
        (!includes(|setting| setting.include_loans_in_net_worth_chart)).then_some(AccountType::Loan),
        (!includes(|setting| setting.include_real_estate_in_net_worth_chart)).then_some(AccountType::RealEstate),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether the account is part of the net worth at `at`: of a type that counts, not left out by
/// the user, and not archived yet (`countsOn`).
#[must_use]
pub fn counts_on(account: &Account, excluded: &[AccountType], at: Timestamp) -> bool {
    account.r#type.counts_in_net_worth() && !excluded.contains(&account.r#type) && !account.is_archived_on(at)
}

/// What the account adds to the total, in the user's currency: a liability always subtracts, an
/// asset keeps its sign, so an overdrawn account lowers the total (`contributionOf`).
///
/// # Errors
///
/// Fails when the exchange rates can't be read.
pub async fn contribution_of(
    account: &Account,
    lookup: &BalanceLookup,
    day: Date,
    user_currency: &str,
    rates: &mut ExchangeRates,
) -> laravel::Result<i64> {
    let converted = rates
        .convert(
            &account.currency_code,
            user_currency,
            lookup.balance_at(account.id, day),
            day,
        )
        .await?;

    Ok(if account.r#type.reduces_net_worth() {
        -converted.abs()
    } else {
        converted
    })
}

/// The net worth at `at`, in the app's timezone: the contributions of the accounts that count then (`at()`).
///
/// # Errors
///
/// Fails when the exchange rates can't be read.
pub async fn total_at(
    accounts: &[Account],
    lookup: &BalanceLookup,
    at: DateTime,
    user_currency: &str,
    excluded: &[AccountType],
    rates: &mut ExchangeRates,
) -> laravel::Result<i64> {
    total_on(accounts, lookup, at.date(), utc(at), user_currency, excluded, rates).await
}

/// The balances of `day`, of the accounts that count at `at`: an instant of that day wherever its
/// clock is.
async fn total_on(
    accounts: &[Account],
    lookup: &BalanceLookup,
    day: Date,
    at: Timestamp,
    user_currency: &str,
    excluded: &[AccountType],
    rates: &mut ExchangeRates,
) -> laravel::Result<i64> {
    let mut total = 0;
    for account in accounts.iter().filter(|account| counts_on(account, excluded, at)) {
        total += contribution_of(account, lookup, day, user_currency, rates).await?;
    }

    Ok(total)
}

/// The net worth at the end of the period and of the previous one, in the user's currency
/// (`totals`): `{current, previous, currency_code}`.
///
/// # Errors
///
/// Fails when the accounts, balances or exchange rates can't be read.
pub async fn totals(user: &User, period: Period) -> laravel::Result<Value> {
    let previous = period.previous();
    let excluded = excluded_types_for(user).await?;
    let accounts = Account::query()
        .filter(accounts_of(user))
        .order_by(Account::id)
        .get()
        .await?;
    let ids: Vec<_> = accounts.iter().map(|account| account.id).collect();
    let lookup = BalanceLookup::for_accounts(&ids, previous.to.date(), period.to.date()).await?;
    let mut rates = ExchangeRates::default();
    let currency = &user.currency_code;

    let mut ends = [0; 2];
    for (total, period) in ends.iter_mut().zip([period, previous]) {
        let (day, at) = (period.to.date(), period.ends_at());
        *total = total_on(&accounts, &lookup, day, at, currency, &excluded, &mut rates).await?;
    }

    Ok(json!({ "current": ends[0], "previous": ends[1], "currency_code": currency }))
}

/// Every account's balance at the end of each month (each day, when `daily`) of the period,
/// in the user's currency (`evolution`). With `unknown_as_null`, a period an account has no figure
/// for reads `null`, as the dashboard chart draws it.
///
/// # Errors
///
/// Fails when the accounts, balances or exchange rates can't be read.
pub async fn evolution(user: &User, period: Period, daily: bool, unknown_as_null: bool) -> laravel::Result<Value> {
    // PHP's `get()` has no order: MySQL reads the rows in the `user_id` index's order, the id's.
    let accounts = Account::query()
        .filter(accounts_of(user))
        .with(Account::bank)
        .order_by(Account::id)
        .get()
        .await?;
    let currency = &user.currency_code;

    if daily {
        account_metrics::net_worth_daily_evolution(currency, &accounts, period, unknown_as_null).await
    } else {
        account_metrics::net_worth_evolution(currency, &accounts, period, user.local_today(), unknown_as_null).await
    }
}

/// The totals and the evolution over the period (`forRange`): `{granularity, current, evolution}`.
///
/// # Errors
///
/// Fails when the accounts, balances or exchange rates can't be read.
pub async fn for_range(user: &User, period: Period, daily: bool, unknown_as_null: bool) -> laravel::Result<Value> {
    Ok(json!({
        "granularity": if daily { "daily" } else { "monthly" },
        "current": totals(user, period).await?,
        "evolution": evolution(user, period, daily, unknown_as_null).await?,
    }))
}

/// [`for_range`], with the accounts that count in the net worth on
/// its last day (`report`): `{granularity, current, evolution, counted_account_ids}`.
///
/// # Errors
///
/// Fails when the accounts, balances or exchange rates can't be read.
pub async fn report(user: &User, period: Period, daily: bool) -> laravel::Result<Value> {
    let excluded = excluded_types_for(user).await?;
    let counted: Vec<_> = Account::query()
        .filter(accounts_of(user))
        .order_by(Account::id)
        .get()
        .await?
        .iter()
        .filter(|account| counts_on(account, &excluded, period.ends_at()))
        .map(|account| account.id)
        .collect();

    let mut report = for_range(user, period, daily, false).await?;
    report["counted_account_ids"] = json!(counted);

    Ok(report)
}

/// The user's accounts, archived ones included.
fn accounts_of(user: &User) -> Condition {
    Account::user_id.eq(user.id) & Account::not_deleted()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loans_and_real_estate_stay_out_until_opted_in() {
        assert_eq!(excluded_types(None), [AccountType::Loan, AccountType::RealEstate]);
    }
}
