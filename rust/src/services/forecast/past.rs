//! `App\Services\Forecast\ForecastPastMonths`: the real months the chart draws before the forecast,
//! today's month last, each with what came in and went out (a transfer between the user's accounts
//! is neither) and the lowest and last balance known.

use std::collections::HashMap;

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::models::{Account, Transaction};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::forecast::calendar::{horizon_end, month_key, month_start};
use crate::services::forecast::history;
use crate::services::forecast::transfers::pair;

/// One real month of an account. `close` and `min` are `None` before its history starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PastMonth {
    pub month: String,
    pub income: i64,
    pub expenses: i64,
    pub close: Option<i64>,
    pub min: Option<i64>,
}

/// The `complete_months` months before `today`'s and today's own, oldest first, of each account,
/// read in one pass (`forAccounts()`).
///
/// # Errors
///
/// Fails when the transactions or the balances can't be read.
pub async fn for_accounts(
    user_id: Uuid,
    space_id: Uuid,
    accounts: &[&Account],
    today: Date,
    complete_months: i32,
) -> laravel::Result<HashMap<Uuid, Vec<PastMonth>>> {
    let from = month_start(today, -complete_months);
    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let flows = flows(
        &history::transactions(user_id, space_id, from, today, None).await?,
        &ids,
    );
    let mut balances = BalanceLookup::for_accounts(&ids, from, today).await?;
    let mut by_account = HashMap::new();

    for id in ids {
        let mut months = Vec::new();
        for offset in -complete_months..=0 {
            let start = month_start(today, offset);
            let end = horizon_end(start, 1).min(today);
            let month = month_key(start);
            let (income, expenses) = flows.get(&(id, month.clone())).copied().unwrap_or_default();
            let (close, min) = balance_range(&mut balances, id, start, end).await?;
            months.push(PastMonth {
                month,
                income,
                expenses,
                close,
                min,
            });
        }
        by_account.insert(id, months);
    }

    Ok(by_account)
}

/// What came in and went out of each account read by month, both positive, the user's share of
/// a shared account; the legs of a transfer between the user's accounts are left out.
fn flows(transactions: &[Transaction], ids: &[Uuid]) -> HashMap<(Uuid, String), (i64, i64)> {
    let legs = pair(transactions);
    let mut flows: HashMap<(Uuid, String), (i64, i64)> = HashMap::new();

    for transaction in transactions {
        if !ids.contains(&transaction.account_id) || legs.contains_key(&transaction.id) {
            continue;
        }
        let Some(account) = transaction.account.try_loaded() else {
            continue;
        };
        let share = account.share_of_amount(transaction.amount);
        let entry = flows
            .entry((transaction.account_id, month_key(transaction.transaction_date)))
            .or_default();
        if transaction.is_income_side() {
            entry.0 += share;
        } else if transaction.is_expense_side() {
            entry.1 -= share;
        }
    }

    flows
}

/// The last and the lowest balance of the days anything is known about, between `start` and `end`.
async fn balance_range(
    balances: &mut BalanceLookup,
    account_id: Uuid,
    start: Date,
    end: Date,
) -> laravel::Result<(Option<i64>, Option<i64>)> {
    let mut close = None;
    let mut min: Option<i64> = None;
    let mut day = start;

    while day <= end {
        if balances.has_history_on(account_id, day).await? {
            let balance = balances.balance_at(account_id, day);
            close = Some(balance);
            min = Some(min.map_or(balance, |min| min.min(balance)));
        }
        day = day.saturating_add(1.day());
    }

    Ok((close, min))
}
