//! The system dashboard's cards: what `DashboardController` computes for each deferred prop.

use std::collections::HashMap;

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Budget, User};
use crate::services::credit_cards::CreditCardStatements;
use crate::services::period::Period;
use crate::services::{account_metrics, cashflow_aggregate, category_spending};
use crate::support::dates::add_months_overflowing;

pub mod setup;
pub mod widgets;

/// `CashflowSummaryService::forComparedPeriods` over the owner's current month.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn cashflow_summary(user: &User) -> laravel::Result<Value> {
    let period = current_month(user);
    cashflow_aggregate::summary(user.id, &user.currency_code, period, period.previous()).await
}

#[derive(FromRow)]
struct FirstDay {
    account_id: Uuid,
    first_day: Option<Date>,
}

/// The last twelve months up to the owner's own current month, a month an account has no figure
/// for reading null, with since when each account's balance is known (`tracked_since`) and since
/// when one was recorded (`balance_since`).
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn net_worth_evolution(user: &User) -> laravel::Result<Value> {
    let today = user.local_today();
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .with((Account::bank, Account::real_estate_detail))
        .order_by(Account::position)
        .order_by(Account::name)
        .get()
        .await?;
    let mut evolution = account_metrics::net_worth_evolution(
        &user.currency_code,
        &accounts,
        add_months_overflowing(today, -12),
        today,
        today,
        true,
    )
    .await?;

    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let first_balances = first_days("account_balances", "balance_date", &ids, false).await?;
    let first_movements = first_days("transactions", "transaction_date", &ids, true).await?;
    if let Some(configs) = evolution["accounts"].as_object_mut() {
        for (id, config) in configs.iter_mut() {
            let id = Uuid::parse_str(id).ok();
            let balance_since = id.and_then(|id| first_balances.get(&id).copied());
            let movement_since = id.and_then(|id| first_movements.get(&id).copied());
            let tracked_since =
                balance_since.map(|balance| movement_since.map_or(balance, |movement| movement.min(balance)));
            config["balance_since"] = json!(balance_since.map(|day| day.to_string()));
            config["tracked_since"] = json!(tracked_since.map(|day| day.to_string()));
        }
    }

    Ok(evolution)
}

/// The earliest `column` of each account's rows of `table` (`withMin()`).
async fn first_days(
    table: &str,
    column: &str,
    ids: &[Uuid],
    soft_deletes: bool,
) -> laravel::Result<HashMap<Uuid, Date>> {
    let mut query = db::table(table).filter(db::col("account_id").is_in(ids.to_vec()));
    if soft_deletes {
        query = query.filter(db::col("deleted_at").is_null());
    }
    let rows = query
        .select((
            "account_id",
            db::raw!(db::AssertSqlSafe(format!("min({column})"))).alias("first_day"),
        ))
        .group_by(["account_id"])
        .get::<FirstDay>()
        .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| Some((row.account_id, row.first_day?)))
        .collect())
}

/// Where the owner's current month went, by the cashflow card's rules, against the month before.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn top_categories(user: &User) -> laravel::Result<Value> {
    let period = current_month(user);
    let spending = category_spending::compared_expense(user, period, None).await?;

    let mut window = date_strings(period);
    window["through"] = json!(user.local_today().to_string());

    Ok(json!({
        "period": window,
        "total": spending.total,
        "categories": spending.categories,
        "uncategorized": {
            "amount": spending.uncategorized,
            "count": category_spending::uncategorized_expense_count(user, period).await?,
        },
        "leaves_out_estimates": category_spending::has_estimates(user, period).await?,
    }))
}

/// The catch-all budget's period in progress: the limit, what the budget itself counts as spent,
/// and the whole days left after today on the owner's clock.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn spending_limit(user: &User) -> laravel::Result<Option<Value>> {
    let Some(mut budget) = catch_all_budget(user).await? else {
        return Ok(None);
    };
    let Some(period) = budget.current_period().await? else {
        return Ok(None);
    };
    let spent: Option<i64> = db::table("budget_transactions")
        .filter(db::col("budget_period_id").eq(period.id))
        .value(db::raw!("cast(sum(amount) as signed)"))
        .await?;

    Ok(Some(json!({
        "budget_id": period.budget_id,
        "allocated": period.allocated_amount,
        "spent": spent.unwrap_or(0),
        "days_left": (period.end_date - user.local_today()).get_days(),
    })))
}

/// What is in use of each live credit card, keyed by account id.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn credit_card_usage(user: &User) -> laravel::Result<Value> {
    let usage = CreditCardStatements::default().live_usage_for(user).await?;
    if usage.is_empty() {
        return Ok(json!([]));
    }

    Ok(Value::Object(
        usage
            .into_iter()
            .map(|(account, usage)| Ok((account.id.to_string(), serde_json::to_value(usage)?)))
            .collect::<laravel::Result<_>>()?,
    ))
}

/// The owner's current month, read on their own clock.
pub fn current_month(user: &User) -> Period {
    let today = user.local_today();
    Period::new(today.first_of_month(), today.last_of_month())
}

/// The 30 days ending on the owner's today, both ends included.
pub fn last_thirty_days(user: &User) -> Period {
    let today = user.local_today();
    Period::new(today.saturating_sub(29.days()), today)
}

/// `PeriodComparator::toDateStrings()`.
pub fn date_strings(period: Period) -> Value {
    json!({ "from": period.from.date().to_string(), "to": period.to.date().to_string() })
}

/// The budget that absorbs everything not claimed by another one, the oldest when there are
/// several (`OnboardingSummaryService::catchAll`).
///
/// # Errors
///
/// Fails when the budgets can't be read.
pub async fn catch_all_budget(user: &User) -> laravel::Result<Option<Budget>> {
    Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::active() & Budget::is_catch_all.eq(true))
        .order_by(Budget::created_at)
        .first()
        .await
}
