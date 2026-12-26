//! What the forecast review shows (`ForecastReviewPresenter`, `ForecastReviewEstimates`,
//! `ForecastUncategorizedShare`): next month's estimates, how much money moved without a
//! category, and the yearly lines the history suggests.

use std::collections::HashMap;

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::ForecastEstimateBasis;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction, User};
use crate::services::exchange_rates::ExchangeRates;
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::estimates::{CategoryEstimate, unusable_budget_names};
use crate::services::forecast::suggestions::{self, ForecastCandidate};
use crate::services::forecast::transfers::{self, TransferEstimate};
use crate::services::forecast::{history, plan};

/// How many complete months the uncategorized share reads.
const UNCATEGORIZED_MONTHS: i32 = 3;

/// The share of uncategorized money, in percent, above which the review warns.
const UNCATEGORIZED_THRESHOLD_PERCENT: i64 = 20;

/// The review of `account_id`, or of every included account when it is `None` or one the
/// forecast leaves out (`ForecastReviewPresenter::present()`).
///
/// # Errors
///
/// Fails when anything the review reads can't be read.
pub async fn present(user: &User, space_id: Uuid, account_id: Option<Uuid>) -> laravel::Result<Value> {
    let today = user.local_today();
    let settings = plan::settings(user.id, space_id).await?;
    let accounts = plan::included(user.id, space_id, &settings).await?;
    let account_id = account_id.filter(|id| accounts.iter().any(|account| account.id == *id));
    let reviewed: Vec<Uuid> = match account_id {
        Some(id) => vec![id],
        None => accounts.iter().map(|account| account.id).collect(),
    };
    let (uncategorized, estimates) = if accounts.is_empty() {
        (Value::Null, Value::Null)
    } else {
        (
            uncategorized_share(user, space_id, &reviewed, today).await?,
            estimates(user, space_id, &accounts, account_id, today).await?,
        )
    };

    Ok(json!({
        "accountId": account_id,
        "uncategorized": uncategorized,
        "estimates": estimates,
        "annual": annual(&suggestions::for_user(user.id, space_id, today).await?, &accounts).await?,
        "accounts": accounts.iter().map(|account| json!({
            "id": account.id,
            "name": account.name,
            "currencyCode": account.currency_code,
        })).collect::<Vec<_>>(),
    }))
}

/// The yearly suggestions, each with the charges it stands on.
async fn annual(suggestions: &[ForecastCandidate], accounts: &[Account]) -> laravel::Result<Vec<Value>> {
    let ids: Vec<Uuid> = suggestions
        .iter()
        .flat_map(|candidate| candidate.transaction_ids.iter().copied())
        .collect();
    let charges: HashMap<Uuid, Transaction> = Transaction::query()
        .filter(Transaction::id.is_in(ids) & Transaction::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|charge| (charge.id, charge))
        .collect();

    Ok(suggestions
        .iter()
        .map(|candidate| {
            json!({
                "key": candidate.review_key(),
                "name": candidate.name,
                "accountId": candidate.account_id,
                "accountName": account(accounts, candidate.account_id).map(|account| &account.name),
                "currencyCode": candidate.currency_code,
                "nextDate": candidate.next_date,
                "amount": candidate.amount,
                "evidence": candidate.transaction_ids.iter().filter_map(|id| charges.get(id)).map(|charge| json!({
                    "date": charge.transaction_date,
                    "amount": charge.amount,
                })).collect::<Vec<_>>(),
            })
        })
        .collect())
}

fn account(accounts: &[Account], id: Uuid) -> Option<&Account> {
    accounts.iter().find(|account| account.id == id)
}

/// Next month's estimates, one row per parent category and account, with their totals in the
/// user's currency (`ForecastReviewEstimates::for()`).
async fn estimates(
    user: &User,
    space_id: Uuid,
    accounts: &[Account],
    account_id: Option<Uuid>,
    today: Date,
) -> laravel::Result<Value> {
    let month = month_key(month_start(today, 1));
    let only = account_id.map(|id| vec![id]);
    let plan = plan::build(user, space_id, only.as_deref(), 2, today).await?;
    // A category the user set to zero stays, so the figure can be changed back.
    let estimates: Vec<&CategoryEstimate> = plan
        .category_estimates
        .iter()
        .filter(|estimate| {
            estimate.month == month && (estimate.amount > 0 || estimate.basis == ForecastEstimateBasis::Adjustment)
        })
        .collect();
    let names = history::category_names(
        estimates.iter().filter_map(|estimate| estimate.category_id).collect(),
        None,
    )
    .await?;
    let rows: Vec<EstimateRow> = estimates
        .iter()
        .map(|estimate| EstimateRow {
            estimate,
            name: estimate.category_id.and_then(|id| names.get(&id)).map(String::as_str),
        })
        .collect();
    let (totals, unconverted) = totals(user, &estimates, accounts, today).await?;
    let parents = history::parent_categories(user.id).await?;

    Ok(json!({
        "month": month,
        "currencyCode": user.currency_code,
        "income": sorted(&rows, true, accounts),
        "expenses": sorted(&rows, false, accounts),
        "transfers": transfer_rows(&plan.transfer_estimates, &month, accounts),
        "totals": totals,
        "unconvertedCurrencies": unconverted,
        "unusableBudgets": unusable_budget_names(user.id, space_id, &parents).await?,
    }))
}

/// A row of next month's estimates, with its category's name.
struct EstimateRow<'a> {
    estimate: &'a CategoryEstimate,
    name: Option<&'a str>,
}

impl EstimateRow<'_> {
    fn to_json(&self, accounts: &[Account]) -> Value {
        let estimate = self.estimate;
        let account = account(accounts, estimate.account_id);

        json!({
            "accountId": estimate.account_id,
            "accountName": account.map(|account| &account.name),
            "currencyCode": account.map(|account| &account.currency_code),
            "categoryId": estimate.category_id,
            "name": self.name,
            "kind": estimate.kind,
            "amount": estimate.amount,
            "basis": estimate.basis,
            "budgetAmount": estimate.budget_amount,
        })
    }
}

/// One side's rows, the largest first, "Other" last.
fn sorted(rows: &[EstimateRow], income: bool, accounts: &[Account]) -> Vec<Value> {
    let mut side: Vec<&EstimateRow> = rows.iter().filter(|row| row.estimate.is_income() == income).collect();
    side.sort_by_key(|row| {
        (
            row.estimate.category_id.is_none(),
            -row.estimate.amount,
            row.name.unwrap_or_default(),
        )
    });

    side.into_iter().map(|row| row.to_json(accounts)).collect()
}

/// The month's usual transfers between the user's accounts, the largest first.
fn transfer_rows(estimates: &[TransferEstimate], month: &str, accounts: &[Account]) -> Vec<Value> {
    let mut rows: Vec<&TransferEstimate> = estimates
        .iter()
        .filter(|estimate| estimate.month == month && estimate.amount > 0)
        .collect();
    rows.sort_by_key(|estimate| -estimate.amount);

    rows.into_iter()
        .map(|estimate| {
            let currency = account(accounts, estimate.from_account_id)
                .or_else(|| account(accounts, estimate.to_account_id))
                .map(|account| &account.currency_code);
            json!({
                "key": estimate.key(),
                "fromAccountName": estimate.from_account_name,
                "toAccountName": estimate.to_account_name,
                "amount": estimate.amount,
                "currencyCode": currency,
            })
        })
        .collect()
}

/// The month's income, spend and net in the user's currency at today's rate, and the currencies
/// without a rate, left out.
async fn totals(
    user: &User,
    estimates: &[&CategoryEstimate],
    accounts: &[Account],
    today: Date,
) -> laravel::Result<(Value, Vec<String>)> {
    let mut rates = ExchangeRates::default();
    let (mut income, mut expenses) = (0, 0);
    let mut unconverted: Vec<String> = Vec::new();

    for estimate in estimates {
        let currency = account(accounts, estimate.account_id)
            .map(|account| account.currency_code.clone())
            .unwrap_or_default();
        match rates
            .convert_or_null(&currency, &user.currency_code, estimate.amount, today)
            .await?
        {
            Some(amount) if estimate.is_income() => income += amount,
            Some(amount) => expenses += amount,
            None if !unconverted.contains(&currency) => unconverted.push(currency),
            None => {}
        }
    }

    Ok((
        json!({ "income": income, "expenses": expenses, "net": income - expenses }),
        unconverted,
    ))
}

/// How much of the money the reviewed accounts moved over the last three complete months had no
/// category, when it is over a fifth of it (`ForecastUncategorizedShare::for()`).
async fn uncategorized_share(user: &User, space_id: Uuid, account_ids: &[Uuid], today: Date) -> laravel::Result<Value> {
    let from = month_start(today, -UNCATEGORIZED_MONTHS);
    let to = month_start(today, 0).saturating_sub(1.day());
    // Transfers pair across every account of the space, as the estimates do.
    let transactions = history::transactions(user.id, space_id, from, to, None).await?;
    let legs = transfers::pair(&transactions);
    let mut by_currency: Vec<(String, Sums)> = Vec::new();

    for transaction in &transactions {
        if !account_ids.contains(&transaction.account_id)
            || legs.get(&transaction.id).is_some_and(|leg| leg.is_internal())
        {
            continue;
        }
        let Some(account) = transaction.account.try_loaded() else {
            continue;
        };
        let amount = transaction.owner_share_of(transaction.amount).abs();
        if amount == 0 {
            continue;
        }
        let sums = match by_currency.iter().position(|(seen, _)| *seen == account.currency_code) {
            Some(index) => &mut by_currency[index].1,
            None => {
                by_currency.push((account.currency_code.clone(), Sums::default()));
                &mut by_currency.last_mut().expect("just pushed").1
            }
        };
        sums.moved += amount;
        if transaction.category_id.is_none() {
            sums.uncategorized += amount;
            sums.count += 1;
        }
    }

    let total = in_user_currency(user, &by_currency, today).await?;
    if total.uncategorized * 100 <= total.moved * UNCATEGORIZED_THRESHOLD_PERCENT {
        return Ok(Value::Null);
    }

    Ok(json!({
        "count": total.count,
        "monthlyAmount": total.uncategorized / i64::from(UNCATEGORIZED_MONTHS),
        "currencyCode": user.currency_code,
        "from": from,
        "to": to,
        "accountIds": account_ids,
    }))
}

#[derive(Default)]
struct Sums {
    moved: i64,
    uncategorized: i64,
    count: i64,
}

/// Each currency's sums added up in the user's; a currency without a rate is left out.
async fn in_user_currency(user: &User, by_currency: &[(String, Sums)], today: Date) -> laravel::Result<Sums> {
    let mut rates = ExchangeRates::default();
    let mut total = Sums::default();

    for (currency, sums) in by_currency {
        let Some(moved) = rates
            .convert_or_null(currency, &user.currency_code, sums.moved, today)
            .await?
        else {
            continue;
        };
        total.moved += moved;
        total.uncategorized += rates
            .convert_or_null(currency, &user.currency_code, sums.uncategorized, today)
            .await?
            .unwrap_or(0);
        total.count += sums.count;
    }

    Ok(total)
}
