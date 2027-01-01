//! What the system dashboard opens with in the first days after onboarding: the "Finish setting up"
//! card, or the state that replaces the spending cards while there is no real movement yet.

use laravel::db::{self, Condition, FromRow};
use laravel::model::{ModelList, Relation, update};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

use crate::enums::{AccountType, LabelSource};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Label, Transaction, User};
use crate::services::onboarding_summary;

/// How long after onboarding the card is offered.
const WINDOW_DAYS: i64 = 14;

/// The card's steps in order, or `None` when there is no card to draw: the window is over, the user
/// hid it, every step is done, or the only movements are onboarding estimates.
///
/// # Errors
///
/// Fails when the user's movements, budgets or accounts can't be read.
pub async fn setup_checklist(user: &User) -> laravel::Result<Option<Value>> {
    if !is_setup_open_for(user) || is_estimate_only(user).await? {
        return Ok(None);
    }

    let imported = imported(user).await?;
    let has_movements = imported.is_some();
    let categorize = if has_movements {
        Some(categorize(user).await?)
    } else {
        None
    };
    let steps: Vec<Value> = [
        imported,
        spending_limit(user, has_movements).await?,
        categorize,
        balance(user).await?,
    ]
    .into_iter()
    .flatten()
    .collect();

    if steps.iter().all(|step| step["done"] == true) {
        return Ok(None);
    }

    Ok(Some(json!({ "steps": steps })))
}

/// Whether the card is on screen asking for the same work as the "N uncategorized transactions"
/// prompt, which then stays quiet: open, on the system dashboard Overview opens, and with movements
/// left without a category.
///
/// # Errors
///
/// Fails when the user's plan or movements can't be read.
pub async fn takes_over_uncategorized_prompt(user: &User) -> laravel::Result<bool> {
    Ok(is_setup_open_for(user)
        && super::widgets::default_dashboard_id(user).await?.is_none()
        && movements(user)
            .filter(Transaction::without_estimates() & Transaction::category_id.is_null())
            .exists()
            .await?)
}

/// Hides the card for good, on every device.
///
/// # Errors
///
/// Fails when the user can't be saved.
pub async fn dismiss_setup_checklist(user: &mut User) -> laravel::Result<()> {
    // Whole seconds, as the timestamp column stores them.
    let now = Timestamp::from_second(laravel::now().timestamp().as_second())?;

    update!(user {
        dashboard_setup_dismissed_at: Some(now)
    })
    .await
}

/// What the system dashboard has instead of real movements: only the onboarding estimates
/// (`estimates`) or only balances (`balances`). `None` for everybody else.
///
/// # Errors
///
/// Fails when the user's movements or accounts can't be read.
pub async fn first_dashboard_state(user: &User) -> laravel::Result<Option<Value>> {
    if !is_before_first_movement(user).await? {
        return Ok(None);
    }

    let estimates = latest_estimates(user).await?;
    if let Some(newest) = estimates.first() {
        let mut state = header(user, "estimates").await?;
        state.insert("estimates".to_owned(), present_estimates(newest, &estimates));
        return Ok(Some(Value::Object(state)));
    }

    if is_balance_only(user).await? {
        let mut state = header(user, "balances").await?;
        let accounts: Vec<Account> = live_accounts(user).get().await?;
        let can_import = accounts.iter().any(Account::accepts_manual_movements);
        state.insert("can_import".to_owned(), json!(can_import));
        return Ok(Some(Value::Object(state)));
    }

    Ok(None)
}

fn is_setup_open_for(user: &User) -> bool {
    let window_start = laravel::now().timestamp() - laravel::time::SignedDuration::from_hours(WINDOW_DAYS * 24);

    user.onboarded_at
        .is_some_and(|onboarded_at| onboarded_at > window_start)
        && user.dashboard_setup_dismissed_at.is_none()
}

/// Whether the only movements are onboarding estimates: their own card asks for the import.
async fn is_estimate_only(user: &User) -> laravel::Result<bool> {
    Ok(is_before_first_movement(user).await? && movements(user).filter(Transaction::estimates()).exists().await?)
}

/// Onboarded, and nothing yet from a bank, a file or a manual entry.
async fn is_before_first_movement(user: &User) -> laravel::Result<bool> {
    Ok(user.onboarded_at.is_some()
        && !movements(user)
            .filter(Transaction::without_estimates())
            .exists()
            .await?)
}

#[derive(FromRow)]
struct ImportedTotals {
    total: i64,
    first_date: Option<Date>,
    last_date: Option<Date>,
}

/// The movements that came from a bank, a file or a manual entry, the months they run over and
/// the account they landed in when there is only one.
async fn imported(user: &User) -> laravel::Result<Option<Value>> {
    let totals = db::table("transactions")
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted() & !estimates_of(user))
        .select((
            db::raw!("count(*)").alias("total"),
            db::raw!("min(transaction_date)").alias("first_date"),
            db::raw!("max(transaction_date)").alias("last_date"),
        ))
        .first::<ImportedTotals>()
        .await?;
    let Some(totals) = totals.filter(|totals| totals.total > 0) else {
        return Ok(None);
    };

    // Deleted accounts count too, as their movements do. Asked account by account, as no index holds
    // both a movement's owner and its account.
    let accounts: Vec<String> = Account::query()
        .filter(
            Account::user_id.eq(user.id)
                & Account::transactions.exists_where(Transaction::not_deleted() & !estimates_of(user)),
        )
        .pluck(Account::name)
        .await?;
    let account_name = match &accounts[..] {
        [name] => Some(name),
        _ => None,
    };

    Ok(Some(json!({
        "key": "imported",
        "done": true,
        "count": totals.total,
        "first_date": totals.first_date.map(|day| day.to_string()),
        "last_date": totals.last_date.map(|day| day.to_string()),
        "accounts_count": accounts.len(),
        "account_name": account_name,
    })))
}

/// The monthly limit onboarding turns the target into: only offered to a user without movements
/// once it exists.
async fn spending_limit(user: &User, has_movements: bool) -> laravel::Result<Option<Value>> {
    let mut budget = onboarding_summary::catch_all(user).await?;
    if budget.is_none() && !has_movements {
        return Ok(None);
    }

    let limit = match budget.as_mut() {
        Some(budget) => budget.current_period().await?.map(|period| period.allocated_amount),
        None => None,
    };
    let target = budget.as_ref().and(answer(user, "target"));

    Ok(Some(json!({
        "key": "spending_limit",
        "done": budget.is_some(),
        "limit": limit,
        "under_last_month": target,
        "currency_code": user.currency_code,
    })))
}

/// Every real movement still without a category, not only this month's.
async fn categorize(user: &User) -> laravel::Result<Value> {
    let count = movements(user)
        .filter(!estimates_of(user) & Transaction::category_id.is_null())
        .count()
        .await?;

    Ok(json!({ "key": "categorize", "done": count == 0, "count": count }))
}

/// The first account that never got a balance, and how many more are like it. Bank-fed accounts
/// get theirs from the sync and a credit card has a limit instead, so neither is asked about.
async fn balance(user: &User) -> laravel::Result<Option<Value>> {
    let accounts: Vec<Account> = live_accounts(user)
        .filter(
            Account::not_archived()
                & Account::banking_connection_id.is_null()
                & Account::r#type.ne(AccountType::CreditCard)
                & !Account::balances.exists(),
        )
        .order_by(Account::position)
        .order_by(Account::name)
        .get()
        .await?;
    let Some(account) = accounts.first() else {
        return Ok(None);
    };

    Ok(Some(json!({
        "key": "balance",
        "done": false,
        "account": {
            "id": account.id,
            "name": account.name,
            "type": account.r#type,
            "currency_code": account.currency_code,
            "banking_connection_id": null,
            "ownership_percentage": account.ownership_percentage,
            "ownership_applies_to_balance": account.ownership_applies_to_balance,
        },
        "others_count": accounts.len() - 1,
    })))
}

/// Accounts, none of them one spending happens in, and no movement at all.
async fn is_balance_only(user: &User) -> laravel::Result<bool> {
    if movements(user).exists().await? {
        return Ok(false);
    }

    let types: Vec<AccountType> = live_accounts(user)
        .filter(Account::not_archived())
        .pluck(Account::r#type)
        .await?;

    Ok(!types.is_empty()
        && !types
            .iter()
            .any(|kind| matches!(kind, AccountType::Checking | AccountType::CreditCard)))
}

/// What the page header says in both states: since when the user tracks, how many accounts, and
/// the spending guess they gave, on the user's own calendar.
async fn header(user: &User, state: &str) -> laravel::Result<Map<String, Value>> {
    let tracking_since = user
        .onboarded_at
        .map(|onboarded_at| onboarded_at.to_zoned_datetime(user.local_timezone()).date().to_string());
    let accounts_count = live_accounts(user).filter(Account::not_archived()).count().await?;

    Ok(Map::from_iter([
        ("state".to_owned(), json!(state)),
        ("today".to_owned(), json!(user.local_today().to_string())),
        ("tracking_since".to_owned(), json!(tracking_since)),
        ("accounts_count".to_owned(), json!(accounts_count)),
        ("spending_guess".to_owned(), json!(answer(user, "spending_guess"))),
        ("currency_code".to_owned(), json!(user.currency_code)),
    ]))
}

/// The estimates of the newest month that holds any, in the account the newest of them is in.
async fn latest_estimates(user: &User) -> laravel::Result<Vec<Transaction>> {
    let newest = movements(user)
        .filter(Transaction::estimates())
        .order_by(Transaction::transaction_date.desc())
        .first()
        .await?;
    let Some(newest) = newest else {
        return Ok(Vec::new());
    };

    let month = newest.transaction_date;
    let mut estimates = movements(user)
        .filter(
            Transaction::estimates()
                & Transaction::account_id.eq(newest.account_id)
                & Transaction::transaction_date.between(month.first_of_month(), month.last_of_month()),
        )
        .get()
        .await?;
    estimates.load((Transaction::category, Transaction::account)).await?;

    Ok(estimates)
}

/// The month the estimates stand for and each row as the user typed it, largest first, named by
/// its category or, once that is gone, the description it was stored with.
fn present_estimates(first: &Transaction, estimates: &[Transaction]) -> Value {
    let mut rows: Vec<(String, String, i64)> = Vec::new();
    for estimate in estimates {
        let key = estimate
            .category_id
            .map_or_else(|| format!("description:{}", estimate.description), |id| id.to_string());
        match rows.iter_mut().find(|(existing, ..)| *existing == key) {
            Some((_, _, amount)) => *amount -= estimate.amount,
            None => {
                let name = estimate
                    .category
                    .as_ref()
                    .map_or_else(|| estimate.description.clone(), |category| category.name.clone());
                rows.push((key, name, -estimate.amount));
            }
        }
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.2));

    let account_id = first
        .account
        .try_loaded()
        .filter(|account| !account.is_deleted() && account.accepts_manual_movements())
        .map(|account| account.id);

    json!({
        "month": first.transaction_date.strftime("%Y-%m").to_string(),
        "count": estimates.len(),
        "total": rows.iter().map(|(_, _, amount)| amount).sum::<i64>(),
        "currency_code": first.currency_code,
        "account_id": account_id,
        "rows": rows.iter().map(|(_, name, amount)| json!({ "name": name, "amount": amount })).collect::<Vec<_>>(),
    })
}

/// An onboarding answer the user gave as a whole number.
fn answer(user: &User, key: &str) -> Option<i64> {
    user.onboarding_answers.as_ref()?.get(key)?.as_i64()
}

/// The user's [`Transaction::estimates`], found from the user's own label: that leaves a handful of
/// rows to rule out, where without the owner every movement's labels are looked up.
fn estimates_of(user: &User) -> Condition {
    Transaction::labels_with_trashed.exists_where(Label::source.eq(LabelSource::Estimate) & Label::user_id.eq(user.id))
}

fn movements(user: &User) -> db::Builder<Transaction> {
    Transaction::query().filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted())
}

fn live_accounts(user: &User) -> db::Builder<Account> {
    Account::query().filter(Account::user_id.eq(user.id) & Account::not_deleted())
}
