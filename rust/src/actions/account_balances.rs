//! A manual account's balance on a day, as the user gives it: the write the accounts page and the
//! public API share (`AccountBalance::updateOrCreate`, `AccountBalanceRecorder::record`).

use laravel::model::create;
use laravel::time::civil::Date;
use laravel::validation::Sometimes;

use crate::models::{Account, AccountBalance};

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

    let Some(mut existing) = existing else {
        let created = create!(AccountBalance {
            account_id: account.id,
            balance_date: date,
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
