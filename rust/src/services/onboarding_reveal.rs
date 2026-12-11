//! `App\Services\OnboardingRevealService`: the answer to the question the guess step made the user
//! commit to, what they actually spent against what they guessed they had. Nothing is categorized
//! yet when it runs, so it reads merchants off the raw rows rather than categories.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db::{self, col};
use laravel::time::civil::{Date, DateTime};
use laravel::time::tz;
use serde_json::{Value, json};

use crate::enums::AccountType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction, User};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::estimate_transactions;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::net_worth;
use crate::services::transaction_currency::converted_amounts;
use crate::support::dates::{add_months_overflowing, year_month};

/// How far back a month worth revealing may be found.
const MONTHS_READ: i32 = 12;

/// Under this, a month's total is an anecdote rather than a month.
const MIN_TRANSACTIONS: usize = 5;

/// How many merchants the screen names before the rest become a count.
const TOP_MERCHANTS: usize = 3;

/// Months a charge has to repeat in, unchanged, to count as recurring.
const RECURRING_MONTHS: i32 = 3;

/// What this user has to be shown (`for`): the spending month, or what they are worth for someone
/// who only added a pension and a mortgage.
///
/// # Errors
///
/// Fails when the database or the exchange rates can't be read.
pub async fn reveal(user: &User) -> laravel::Result<Value> {
    match spending(user).await? {
        Some(spending) => Ok(spending),
        None => assets(user).await,
    }
}

/// The month the reveal is written about, or `None` when no month holds enough movements for the
/// number to mean anything (`spending`). Not necessarily last month: a file exported months ago is
/// still a real import.
///
/// # Errors
///
/// Fails when the database or the exchange rates can't be read.
pub async fn spending(user: &User) -> laravel::Result<Option<Value>> {
    let since = window_start();
    let outgoings = recent_outgoings(user, since).await?;
    let mut by_month: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, transaction) in outgoings.iter().enumerate() {
        by_month
            .entry(year_month(transaction.transaction_date))
            .or_default()
            .push(index);
    }

    // A month the user typed their main expenses into is a whole month by construction, however
    // few rows it took to say so.
    let estimates = estimate_transactions::months_by_id(user, since).await?;
    let candidates: Vec<&String> = by_month
        .iter()
        .rev()
        .filter(|(month, rows)| {
            rows.len() >= MIN_TRANSACTIONS || estimates.values().any(|estimated| estimated == *month)
        })
        .map(|(month, _)| month)
        .collect();
    let Some(latest) = candidates.first() else {
        return Ok(None);
    };

    // The running month is only revealed when it is all there is: two days of it set against a
    // guess about a whole one reads as an underspend nobody achieved. On the user's own calendar,
    // which estimates are dated by.
    let today = user.local_today();
    let running = year_month(today);
    let month = (*candidates.iter().find(|month| ***month != running).unwrap_or(latest)).clone();

    let currency = &user.currency_code;
    let converted = converted_amounts(&outgoings, currency).await?;
    let rows = &by_month[&month];
    let month_rows: Vec<(&Transaction, i64)> = rows
        .iter()
        .map(|&index| (&outgoings[index], converted[index]))
        .collect();
    // A month mixing estimates with real movements is a real month with a few blanks filled in.
    let is_estimate = month_rows
        .iter()
        .all(|(transaction, _)| estimates.contains_key(&transaction.id));

    let mut reveal = json!({
        "variant": "spending",
        "currency_code": currency,
        "month": month,
        "is_last_month": month == year_month(add_months_overflowing(today.first_of_month(), -1)),
        // The month has not finished, so neither the comparison against the guess nor the
        // annualisation the screen draws from it holds.
        "is_partial": month == running,
        // Outgoings are stored negative and the screen states a spend.
        "spent": -month_rows.iter().map(|(_, amount)| amount).sum::<i64>(),
        "merchants": top_merchants(&month_rows),
        "merchant_count": merchant_count(user).await?,
        "recurring_count": recurring_merchants(&outgoings, &by_month, &month),
        "is_estimate": is_estimate,
    });
    if is_estimate {
        reveal["estimates"] = estimate_lines(&month_rows);
    }

    Ok(Some(reveal))
}

/// The expenses the user typed in for the month, biggest first.
fn estimate_lines(rows: &[(&Transaction, i64)]) -> Value {
    let mut lines: Vec<(&str, i64)> = rows
        .iter()
        .map(|(transaction, amount)| (transaction.description.as_str(), -amount))
        .collect();
    lines.sort_by_key(|(_, amount)| std::cmp::Reverse(*amount));

    lines
        .into_iter()
        .map(|(name, amount)| json!({ "name": name, "amount": amount }))
        .collect()
}

/// Every movement that took money out over the window, on an account that keeps a ledger and
/// without what an archived account stopped contributing (`countingTowardsTotals`). Loaded rather
/// than summed in SQL so each amount is converted and weighted as every other total is.
async fn recent_outgoings(user: &User, since: Date) -> laravel::Result<Vec<Transaction>> {
    Transaction::query()
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::amount.lt(0)
                & Transaction::transaction_date.ge(since)
                & col("accounts.type").is_in(AccountType::WITH_TRANSACTION_LEDGER)
                & Transaction::without_archived_account_activity(),
        )
        .with(Transaction::account)
        .get()
        .await
}

/// The first day a month worth revealing may start on, on the app's (UTC) calendar.
fn window_start() -> Date {
    add_months_overflowing(User::today_of(None).first_of_month(), -(MONTHS_READ - 1))
}

/// Who the user paid most that month, largest first. Rows nobody can name still count towards the
/// total, but are no merchant.
fn top_merchants(rows: &[(&Transaction, i64)]) -> Value {
    let mut totals: Vec<(&str, i64)> = Vec::new();
    for (transaction, amount) in rows {
        let merchant = merchant_of(transaction);
        match totals.iter_mut().find(|(name, _)| *name == merchant) {
            Some((_, total)) => *total -= amount,
            None => totals.push((merchant, -amount)),
        }
    }
    totals.retain(|(name, _)| !name.is_empty());
    totals.sort_by_key(|(_, total)| std::cmp::Reverse(*total));

    totals
        .into_iter()
        .take(TOP_MERCHANTS)
        .map(|(name, amount)| json!({ "name": name, "amount": amount }))
        .collect()
}

/// Who a movement was paid to: the counterparty a bank names, else the description a file
/// carries. PHP's `?:`, so a counterparty of `"0"` reads as none.
fn merchant_of(transaction: &Transaction) -> &str {
    match transaction.creditor_name.as_deref() {
        Some(name) if !name.is_empty() && name != "0" => name,
        _ => &transaction.description,
    }
}

/// How many distinct merchants the categorizing step has to turn into categories, over everything
/// still uncategorized: the pile that step actually works on.
async fn merchant_count(user: &User) -> laravel::Result<i64> {
    let count: Option<i64> = db::table("transactions")
        .filter(
            Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::pending_ai_categorization(),
        )
        .value(db::raw!(
            "count(distinct coalesce(nullif(creditor_name, ''), description))"
        ))
        .await?;

    Ok(count.unwrap_or(0))
}

/// How many merchants charged the same amount in each of the three months ending with `month`.
/// Grouped by merchant and exact amount under PHP's `merchant|amount` key, whose merchant is read
/// back as the text before the first `|`.
fn recurring_merchants(outgoings: &[Transaction], by_month: &BTreeMap<String, Vec<usize>>, month: &str) -> usize {
    let first = Date::strptime("%Y-%m-%d", format!("{month}-01")).expect("a month key is a valid date");
    let mut months_by_charge: HashMap<String, HashSet<&str>> = HashMap::new();
    for back in 0..RECURRING_MONTHS {
        let window_month = year_month(add_months_overflowing(first, -back));
        let Some((key, rows)) = by_month.get_key_value(&window_month) else {
            continue;
        };
        for &index in rows {
            let transaction = &outgoings[index];
            months_by_charge
                .entry(format!("{}|{}", merchant_of(transaction), transaction.amount))
                .or_default()
                .insert(key);
        }
    }

    months_by_charge
        .iter()
        .filter(|(_, months)| months.len() == RECURRING_MONTHS as usize)
        .map(|(key, _)| key.split('|').next().unwrap_or_default())
        .filter(|merchant| !merchant.is_empty())
        .collect::<HashSet<_>>()
        .len()
}

/// The other half of the flow: someone with no spending to read is shown what they are worth,
/// every account included with no chart preference applied (a mortgage typed in two steps ago is
/// on its receipt), and offered the half they are missing (`assets`).
async fn assets(user: &User) -> laravel::Result<Value> {
    let accounts = user.accounts().get().await?;
    let now: DateTime = laravel::now().with_time_zone(tz::TimeZone::UTC).datetime();
    let ids: Vec<_> = accounts.iter().map(|account| account.id).collect();
    let lookup = BalanceLookup::for_accounts(&ids, now.date(), now.date()).await?;
    let currency = &user.currency_code;
    let has_spending_accounts = accounts.iter().any(|account| account.r#type.has_transaction_ledger());
    let mut rates = ExchangeRates::default();

    let mut balances = Vec::new();
    for account in accounts
        .iter()
        .filter(|account| net_worth::counts_on(account, &[], now))
    {
        let balance = net_worth::contribution_of(account, &lookup, now, currency, &mut rates).await?;
        balances.push((account, balance));
    }
    balances.sort_by_key(|(_, balance)| std::cmp::Reverse(*balance));

    Ok(json!({
        "variant": "assets",
        "currency_code": currency,
        // Which of the two silences this is: a current account whose movements held no month, or
        // no current account at all.
        "has_spending_accounts": has_spending_accounts,
        "quick_expenses_account": if has_spending_accounts { quick_expenses_account(&accounts) } else { Value::Null },
        "net_worth": net_worth::total_at(&accounts, &lookup, now, currency, &[], &mut rates).await?,
        "accounts": balances
            .into_iter()
            .map(|(account, balance)| json!({
                "id": account.id,
                "name": account.name,
                "connected": account.banking_connection_id.is_some(),
                "balance": balance,
            }))
            .collect::<Vec<_>>(),
    }))
}

/// The account the user can type last month's expenses into: one that takes movements by hand, a
/// current account before any other, then the oldest.
fn quick_expenses_account(accounts: &[Account]) -> Value {
    let mut candidates: Vec<&Account> = accounts.iter().collect();
    candidates.sort_by_key(|account| (account.r#type != AccountType::Checking, account.created_at, account.id));

    candidates
        .into_iter()
        .find(|account| account.accepts_manual_movements())
        .map_or(Value::Null, |account| {
            json!({
                "id": account.id,
                "name": account.name,
                "currency_code": account.currency_code,
            })
        })
}
