//! A manual account's balance on a day, as the user gives it: the write the accounts page and the
//! public API share (`AccountBalance::updateOrCreate`, `AccountBalanceRecorder::record`).

use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::validation::Sometimes;

use crate::models::{Account, AccountBalance};
use crate::support::mysql_date;

/// The day's balance as written, and whether the day was new (`wasRecentlyCreated`).
pub struct Recorded {
    pub balance: AccountBalance,
    pub created: bool,
}

/// The user's own figure for the day, replacing the one there: `AccountBalance::updateOrCreate`.
/// An invested amount left out leaves the stored one alone, where a `null` clears it. No longer
/// `derived`, so the backwards balance walk stops recalculating the day.
///
/// # Errors
///
/// Fails when the balance can't be read or written.
pub async fn record(
    account: &Account,
    date: Date,
    balance: i64,
    invested_amount: Sometimes<Option<i64>>,
) -> laravel::Result<Recorded> {
    let existing = account
        .balances()
        .filter(AccountBalance::balance_date.eq(date))
        .first()
        .await?;

    write(account, existing, || Ok(date), balance, invested_amount).await
}

/// [`record`] for a day as the public API sends it: `AccountBalanceRecorder::record` hands the
/// string to MySQL as it is, which finds the day's row by comparing the column with it and, when
/// there is none, reads it into the new row or refuses it.
///
/// # Errors
///
/// Fails when the balance can't be read or written, or MySQL would refuse the day.
pub async fn record_as_sent(
    account: &Account,
    sent: &str,
    balance: i64,
    invested_amount: Sometimes<Option<i64>>,
) -> laravel::Result<Recorded> {
    let existing = account
        .balances()
        .filter(db::col("balance_date").eq(sent.to_owned()))
        .first()
        .await?;
    let new_day = || mysql_date::stored(sent).or_abort(500);

    write(account, existing, new_day, balance, invested_amount).await
}

/// Updates `existing`, or creates the day's row on the day `new_day` gives.
async fn write(
    account: &Account,
    existing: Option<AccountBalance>,
    new_day: impl FnOnce() -> laravel::Result<Date>,
    balance: i64,
    invested_amount: Sometimes<Option<i64>>,
) -> laravel::Result<Recorded> {
    let Some(mut existing) = existing else {
        let created = create!(AccountBalance {
            account_id: account.id,
            balance_date: new_day()?,
            balance: balance,
            derived: false,
            invested_amount: invested_amount.present().copied().flatten(),
        })
        .await?;
        return Ok(Recorded {
            balance: created,
            created: true,
        });
    };

    let mut changes = existing.update().balance(balance).derived(false);
    if let Sometimes::Present(invested_amount) = invested_amount {
        changes = changes.invested_amount(invested_amount);
    }
    changes.await?;

    Ok(Recorded {
        balance: existing,
        created: false,
    })
}
