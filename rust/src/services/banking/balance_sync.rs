//! `App\Services\Banking\BalanceSyncService`: an Enable Banking account's balance, and the daily
//! balances before it worked out backwards from its movements.

use std::collections::HashSet;

use laravel::db::{self, FromRow, values};
use laravel::model::create;
use laravel::time::civil::Date;
use serde_json::Value;

use super::enable_banking::EnableBankingProvider;
use super::transaction_sync::{day, malformed};
use crate::enums::TransactionSource;
use crate::models::{Account, AccountBalance};
use crate::support::{loose_casts, money};

/// The balance types the sync keeps, in order of preference: closing booked, interim available,
/// interim booked, opening booked, expected.
const PREFERRED_BALANCE_TYPES: [&str; 5] = ["CLBD", "ITAV", "ITBD", "OPBD", "XPCD"];

/// The transaction sources the backwards walk subtracts: what the bank sent, and what the user
/// imported, which explains how the bank's balance moved across a hole in its transaction list.
/// Hand-entered rows stay out: nothing says the bank ever counted one.
pub const WALKED_SOURCES: [TransactionSource; 2] = [TransactionSource::EnableBanking, TransactionSource::Imported];

/// Stores the balance the bank reports for `account` as the balance of its reference day, the bank's
/// word on it (`derived` false), and returns that day when it gave one. An account the sync doesn't
/// key reads nothing.
///
/// # Errors
///
/// The provider's failure (a [`super::BankingError`]), a reply PHP can't read (no `balances`, a
/// balance without an amount, or, once the balance is stored, without a type), or a failed query.
pub async fn sync(provider: &EnableBankingProvider, account: &Account) -> laravel::Result<Option<Date>> {
    let Some(external_id) = account
        .external_account_id
        .as_deref()
        .filter(|id| !id.is_empty() && *id != "0")
    else {
        return Ok(None);
    };
    let reply = provider.balances(external_id).await?;
    let balances = key(&reply, "balances")?;
    if !loose_casts::bool(balances) {
        return Ok(None);
    }
    let Some(balance) = preferred_balance(balances)?.filter(|balance| loose_casts::bool(balance)) else {
        return Ok(None);
    };

    let amount = money::to_minor(
        loose_casts::float(key(key(balance, "balance_amount")?, "amount")?),
        &account.currency_code,
    );
    let date = match &balance["reference_date"] {
        Value::Null => laravel::now().date(),
        date => day(&super::transaction_fingerprint::string(date)?)?,
    };
    AccountBalance::update_or_create(
        AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(date),
        create!(AccountBalance {
            account_id: account.id,
            balance_date: date,
            balance: amount,
            derived: false,
            ..
        }),
    )
    .await?;

    // PHP logs the type without `??`: a balance without one is stored, then the log line fails.
    let balance_type = key(balance, "balance_type")?;
    tracing::info!(account_id = %account.id, balance = amount, date = %date, r#type = %balance_type, "Synced balance");

    Ok(Some(date))
}

/// One day's movements, on the day the bank gave them.
#[derive(FromRow)]
struct DailyTotal {
    bank_date: Date,
    total: i64,
}

/// Works the daily balances out backwards from the latest one, subtracting each day's movements,
/// for the days before it. Only rows this walk wrote itself (`derived`) are its to correct: a
/// balance the bank or the user stated stays as it is.
///
/// # Errors
///
/// Fails when the balances or the movements can't be read or written.
pub async fn calculate_historical_balances(account: &Account) -> laravel::Result<()> {
    let Some(reference) = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date.desc())
        .first()
        .await?
    else {
        return Ok(());
    };
    let stated: HashSet<Date> = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id) & AccountBalance::derived.eq(false))
        .pluck(AccountBalance::balance_date)
        .await?
        .into_iter()
        .collect();

    // A movement counts on the day the bank gave it, even when the user moved it to another.
    let (account_id, sources, reference_date) = (account.id, WALKED_SOURCES.to_vec(), reference.balance_date);
    let daily_totals: Vec<DailyTotal> = db::query!(
        "SELECT COALESCE(source_date, transaction_date) AS bank_date, CAST(SUM(amount) AS SIGNED) AS total
         FROM transactions
         WHERE account_id = {account_id} AND source IN ({...sources}) AND deleted_at IS NULL
           AND COALESCE(source_date, transaction_date) <= {reference_date}
         GROUP BY COALESCE(source_date, transaction_date)
         ORDER BY bank_date DESC"
    )
    .select_as::<DailyTotal>()
    .await?;
    if daily_totals.is_empty() {
        return Ok(());
    }

    let now = laravel::now().timestamp();
    let mut running = reference.balance;
    let mut rows = Vec::new();
    for DailyTotal { bank_date: date, total } in daily_totals {
        if date < reference.balance_date && !stated.contains(&date) {
            rows.push(values! {
                id: laravel::str::uuid(),
                account_id: account.id,
                balance_date: date,
                balance: running,
                derived: true,
                created_at: now,
                updated_at: now,
            });
        }
        running -= total;
    }
    if !rows.is_empty() {
        // `derived` stays out of the update: every row this meets was skipped unless it was the
        // walk's own.
        db::table("account_balances")
            .upsert(rows, ["account_id", "balance_date"], ["balance", "updated_at"])
            .await?;
    }

    tracing::info!(
        account_id = %account.id,
        reference_date = %reference.balance_date,
        reference_balance = reference.balance,
        "Calculated historical balances"
    );

    Ok(())
}

/// The first balance of the most preferred type, else the first one listed.
fn preferred_balance(balances: &Value) -> laravel::Result<Option<&Value>> {
    let listed: Vec<&Value> = match balances {
        Value::Array(items) => items.iter().collect(),
        Value::Object(items) => items.values().collect(),
        _ => {
            return Err(malformed(
                "selectPreferredBalance(): Argument #1 ($balances) must be of type array",
            ));
        }
    };
    for balance_type in PREFERRED_BALANCE_TYPES {
        if let Some(balance) = listed
            .iter()
            .find(|balance| balance["balance_type"].as_str() == Some(balance_type))
        {
            return Ok(Some(balance));
        }
    }

    // `$balances[0] ?? null`: the first of a list, the `"0"` key of an object.
    Ok(match balances {
        Value::Array(items) => items.first(),
        _ => balances.get("0"),
    }
    .filter(|balance| !balance.is_null()))
}

/// `$value[$key]` without `??`: PHP warns, and the warning fails the sync, when the key is missing
/// or the value is not an array.
fn key<'a>(value: &'a Value, key: &str) -> laravel::Result<&'a Value> {
    value
        .as_object()
        .and_then(|fields| fields.get(key))
        .ok_or_else(|| malformed(&format!("Undefined array key \"{key}\"")))
}
