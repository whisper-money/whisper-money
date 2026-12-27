//! `App\Services\ManualBalanceAdjuster`: moving a manual account's balance snapshots with the
//! transactions written on it, when the user asks for it.

use laravel::db;
use laravel::model::create;
use laravel::time::civil::Date;

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountBalance, Transaction};
use crate::services::exchange_rates::ExchangeRates;

/// What a transaction contributes to its account's balance: an edit of any of these moves it
/// (`BALANCE_AFFECTING_ATTRIBUTES`). The currency belongs with the amount, as the snapshots are held
/// in the account's own currency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceContribution {
    pub account_id: laravel::str::Uuid,
    pub transaction_date: Date,
    pub amount: i64,
    pub currency_code: String,
}

impl From<&Transaction> for BalanceContribution {
    fn from(transaction: &Transaction) -> Self {
        Self {
            account_id: transaction.account_id,
            transaction_date: transaction.transaction_date,
            amount: transaction.amount,
            currency_code: transaction.currency_code.clone(),
        }
    }
}

/// Applies a new transaction to its account's balances: seeds a snapshot on its day (from the
/// balance carried forward to it when there is none), then shifts that day and every later one by
/// the amount. Returns whether any balance moved.
///
/// # Errors
///
/// Fails when the account, the rates or the balances can't be read or written.
pub async fn apply_created(transaction: &BalanceContribution) -> laravel::Result<bool> {
    let Some((account, amount)) = owned_amount(transaction).await? else {
        return Ok(false);
    };
    let day = transaction.transaction_date;

    let carried_forward = carried_forward_balance(&account, day).await?;
    AccountBalance::first_or_create(
        AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(day),
        create!(AccountBalance {
            account_id: account.id,
            balance_date: day,
            balance: carried_forward,
        }),
    )
    .await?;

    shift_balances_from(&account, day, amount).await?;

    Ok(true)
}

/// Takes a deleted transaction back off its account's balances: its day and every later one, the
/// mirror of [`apply_created`]. Returns whether any balance moved.
///
/// # Errors
///
/// Fails when the account, the rates or the balances can't be read or written.
pub async fn reverse_deleted(transaction: &BalanceContribution) -> laravel::Result<bool> {
    let Some((account, amount)) = owned_amount(transaction).await? else {
        return Ok(false);
    };

    shift_balances_from(&account, transaction.transaction_date, -amount).await?;

    Ok(true)
}

/// Moves an edited transaction's contribution: off the account, day and amount it had, onto the
/// ones it has, when they differ. Returns whether either side moved a balance; each side no-ops on
/// an account that doesn't own its balance, so moving a row onto one still unwinds the other.
///
/// # Errors
///
/// Fails when the account, the rates or the balances can't be read or written.
pub async fn reapply(before: &BalanceContribution, after: &BalanceContribution) -> laravel::Result<bool> {
    if before == after {
        return Ok(false);
    }
    let reversed = reverse_deleted(before).await?;
    let applied = apply_created(after).await?;

    Ok(reversed || applied)
}

/// The account, when it owns its balance, and the amount as it holds it. A connected account's
/// balance comes from the bank and a credit card has no balance, so neither is moved; nor is one
/// when the day has no rate to convert the amount with, rather than shift it by an unconverted
/// figure. Applying and reversing read the same day's rate, so they cancel out exactly.
async fn owned_amount(transaction: &BalanceContribution) -> laravel::Result<Option<(Account, i64)>> {
    let account = Account::query()
        .filter(Account::id.eq(transaction.account_id) & Account::not_deleted())
        .first()
        .await?;
    let Some(account) = account.filter(|account| !account.is_connected() && account.r#type.has_balance()) else {
        return Ok(None);
    };

    let source = if transaction.currency_code.is_empty() {
        &account.currency_code
    } else {
        &transaction.currency_code
    };
    let amount = ExchangeRates::default()
        .convert_or_null(
            source,
            &account.currency_code,
            transaction.amount,
            transaction.transaction_date,
        )
        .await?;
    let Some(amount) = amount else {
        tracing::warn!(
            account_id = %account.id,
            source = %transaction.currency_code,
            target = %account.currency_code,
            date = %transaction.transaction_date,
            "Balance left untouched: no rate to convert the transaction with"
        );
        return Ok(None);
    };

    Ok(Some((account, amount)))
}

/// In a transaction because the framework runs a lone write again when the connection drops, which
/// would shift the balances twice if the first had been committed.
async fn shift_balances_from(account: &Account, day: Date, delta: i64) -> laravel::Result<()> {
    db::transaction(async |_| {
        account
            .balances()
            .filter(AccountBalance::balance_date.ge(day))
            .increment(AccountBalance::balance, delta)
            .await?;

        Ok(())
    })
    .await
}

/// The latest balance strictly before `day`, or 0.
async fn carried_forward_balance(account: &Account, day: Date) -> laravel::Result<i64> {
    Ok(account
        .balances()
        .filter(AccountBalance::balance_date.lt(day))
        .order_by(AccountBalance::balance_date.desc())
        .value(AccountBalance::balance)
        .await?
        .unwrap_or(0))
}
