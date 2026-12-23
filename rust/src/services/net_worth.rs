//! `App\Services\NetWorthCalculator` and `App\Services\NetWorthAnalyticsService`: the user's net
//! worth on a day, in their currency, and every account's balance over a period.
//!
//! `report()` is the public API's net worth.

use laravel::db::Condition;
use laravel::time::ToSpan;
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
pub fn counts_on(account: &Account, excluded: &[AccountType], at: DateTime) -> bool {
    account.r#type.counts_in_net_worth() && !excluded.contains(&account.r#type) && !account.is_archived_on(utc(at))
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
    at: DateTime,
    user_currency: &str,
    rates: &mut ExchangeRates,
) -> laravel::Result<i64> {
    let day = at.date();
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

/// The net worth at `at`: the contributions of the accounts that count then (`at()`).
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
    let mut total = 0;
    for account in accounts.iter().filter(|account| counts_on(account, excluded, at)) {
        total += contribution_of(account, lookup, at, user_currency, rates).await?;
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

    Ok(json!({
        "current": total_at(&accounts, &lookup, period.to, currency, &excluded, &mut rates).await?,
        "previous": total_at(&accounts, &lookup, previous.to, currency, &excluded, &mut rates).await?,
        "currency_code": currency,
    }))
}

/// Every account's balance at the end of each month (each day, when `daily`) from `from` to `to`,
/// in the user's currency (`evolution`). With `unknown_as_null`, a period an account has no figure
/// for reads `null`, as the dashboard chart draws it.
///
/// # Errors
///
/// Fails when the accounts, balances or exchange rates can't be read.
pub async fn evolution(
    user: &User,
    from: Date,
    to: Date,
    daily: bool,
    unknown_as_null: bool,
) -> laravel::Result<Value> {
    // PHP's `get()` has no order: MySQL reads the rows in the `user_id` index's order, the id's.
    let accounts = Account::query()
        .filter(accounts_of(user))
        .with(Account::bank)
        .order_by(Account::id)
        .get()
        .await?;
    let currency = &user.currency_code;

    if daily {
        account_metrics::net_worth_daily_evolution(currency, &accounts, from, to, unknown_as_null).await
    } else {
        account_metrics::net_worth_evolution(currency, &accounts, from, to, user.local_today(), unknown_as_null).await
    }
}

/// The totals and the evolution over the period (`forRange`): `{granularity, current, evolution}`.
///
/// # Errors
///
/// Fails when the accounts, balances or exchange rates can't be read.
pub async fn for_range(user: &User, period: Period, daily: bool, unknown_as_null: bool) -> laravel::Result<Value> {
    let last = match period.to.date() {
        _ if daily => period.last_whole_day(),
        // `to`'s month starts, on its own clock, before it does on `from`'s.
        last if period.ahead() < 0 => last.first_of_month().saturating_sub(1.day()),
        last => last,
    };
    let mut evolution = evolution(user, period.from.date(), last, daily, unknown_as_null).await?;
    for point in evolution["data"].as_array_mut().into_iter().flatten() {
        // Each point ends its day or month on `from`'s clock.
        if let Some(ends_at) = point["timestamp"].as_i64().filter(|_| period.offset() != 0) {
            point["timestamp"] = json!(ends_at - period.offset());
        }
    }

    Ok(json!({
        "granularity": if daily { "daily" } else { "monthly" },
        "current": totals(user, period).await?,
        "evolution": evolution,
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
        .filter(|account| counts_on(account, &excluded, period.to))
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
