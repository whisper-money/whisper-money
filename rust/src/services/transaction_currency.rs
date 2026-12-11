//! `App\Services\Concerns\ConvertsTransactionCurrency`: loaded transactions' amounts in the user's
//! currency, reduced to the owner's share of the account, for whoever adds them up row by row.

use laravel::time::civil::Date;

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction};
use crate::services::exchange_rates::ExchangeRates;

/// Each row's amount in `currency` at the owner's share (`convertTransactionAmount`), in the
/// rows' order, the rates of every foreign day read up front (`preloadExchangeRates`). Reads the
/// loaded `account`.
///
/// # Errors
///
/// Fails when the rates can't be read.
pub async fn converted_amounts(transactions: &[Transaction], currency: &str) -> laravel::Result<Vec<i64>> {
    let mut rates = ExchangeRates::default();
    let foreign_days: Vec<Date> = transactions
        .iter()
        .filter(|transaction| !row_currency(transaction, currency).eq_ignore_ascii_case(currency))
        .map(|transaction| transaction.transaction_date)
        .collect();
    rates.preload(currency, &foreign_days).await?;

    let mut amounts = Vec::with_capacity(transactions.len());
    for transaction in transactions {
        let full = rates
            .convert(
                row_currency(transaction, currency),
                currency,
                transaction.amount,
                transaction.transaction_date,
            )
            .await?;
        amounts.push(transaction.owner_share_of(full));
    }

    Ok(amounts)
}

/// The loaded account unless it was deleted, which PHP's soft-delete scope reads as missing.
#[must_use]
pub fn live_account(transaction: &Transaction) -> Option<&Account> {
    transaction.account.try_loaded().filter(|account| !account.is_deleted())
}

/// The currency an amount is booked in: the row's own, else its account's, else the user's
/// (`sourceCurrency`).
#[must_use]
pub fn source_currency<'a>(row_currency: Option<&'a str>, account: Option<&'a Account>, currency: &'a str) -> &'a str {
    row_currency
        .filter(|code| !code.is_empty())
        .or_else(|| {
            account
                .map(|account| account.currency_code.as_str())
                .filter(|code| !code.is_empty())
        })
        .unwrap_or(currency)
}

fn row_currency<'a>(transaction: &'a Transaction, currency: &'a str) -> &'a str {
    source_currency(Some(&transaction.currency_code), live_account(transaction), currency)
}
