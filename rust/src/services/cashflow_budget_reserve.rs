//! `App\Services\CashflowBudgetReserveService`: what the user's budgets still hold back from a
//! cashflow period, and how much of its spending they cover.

use laravel::db::{self, col};
use laravel::model::Relation;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use crate::enums::{BudgetPeriodType, CashflowBlock};
use crate::models::concerns::SoftDeletes;
use crate::models::{Budget, BudgetPeriod, Transaction, User};
use crate::services::cashflow_block::{self, TrackedIds};
use crate::services::period::Period;
use crate::services::transaction_currency::converted_amounts;

/// The longest a month gets; any longer range is read as a quarter.
const MAX_MONTH_DAYS: i64 = 31;

/// The longest a quarter gets; any longer range is read as a year.
const MAX_QUARTER_DAYS: i64 = 92;

/// `reserved`, the positive margins of the budget periods overlapping the range that are in
/// progress on the user's today, `budgets`, those periods with their margins, and the
/// [`expense_split`] (`forPeriod`). Only the budgets whose period fits the range count: weekly,
/// bi-weekly and monthly ones for up to a month, those plus quarterly ones for up to a quarter,
/// yearly ones for anything longer.
///
/// # Errors
///
/// Fails when the budgets, their spending, the transactions or the rates can't be read.
pub async fn for_period(user: &User, period: Period, expense: i64) -> laravel::Result<Map<String, Value>> {
    let budgets = open_budget_margins(user, period).await?;
    let reserved: i64 = budgets
        .iter()
        .map(|row| row["margin"].as_i64().unwrap_or(0).max(0))
        .sum();

    let mut figures = Map::new();
    figures.insert("reserved".to_owned(), json!(reserved));
    figures.insert("budgets".to_owned(), Value::Array(budgets));
    figures.extend(expense_split(user, period, expense).await?);

    Ok(figures)
}

/// `expense` split by the expense type of the budgets tracking it (`expenseSplit`): fixed,
/// variable, and general for what no budget tracks. The three add up to `expense`.
///
/// # Errors
///
/// Fails when the budgets, the transactions or the rates can't be read.
pub async fn expense_split(user: &User, period: Period, expense: i64) -> laravel::Result<Map<String, Value>> {
    let tracked = cashflow_block::tracked_ids(user.id, period).await?;
    let fixed = budgeted_expense(user, period, CashflowBlock::Fixed, &tracked).await?;
    let variable = budgeted_expense(user, period, CashflowBlock::Variable, &tracked).await?;

    let mut split = Map::new();
    split.insert("fixed_expense".to_owned(), json!(fixed));
    split.insert("variable_expense".to_owned(), json!(variable));
    split.insert("general_expense".to_owned(), json!(expense - fixed - variable));

    Ok(split)
}

/// A budget period's row: `{budget_id, budget_period_id, name, start_date, end_date,
/// expense_type, allocated, spent, margin}`, the margin ignoring any carried-over amount.
async fn open_budget_margins(user: &User, period: Period) -> laravel::Result<Vec<Value>> {
    let (from, to) = (period.from.date(), period.to.date());
    let mut periods = BudgetPeriod::query()
        .filter(
            BudgetPeriod::budget.exists_where(
                Budget::user_id.eq(user.id)
                    & Budget::not_deleted()
                    & Budget::archived_at.is_null()
                    & Budget::period_type.is_in(period_types_for(period.days())),
            ) & BudgetPeriod::overlapping(from, to)
                & BudgetPeriod::covering(user.local_today()),
        )
        .with(BudgetPeriod::budget)
        .order_by(BudgetPeriod::start_date)
        .get()
        .await?;

    let spent = spent_by_period(periods.iter().map(|period| period.id).collect()).await?;

    Ok(periods
        .iter_mut()
        .filter_map(|budget_period| {
            let budget = budget_period.budget.try_loaded()?;
            let spent = spent
                .iter()
                .find(|(id, _)| *id == budget_period.id)
                .map_or(0, |(_, amount)| *amount);
            Some(json!({
                "budget_id": budget_period.budget_id,
                "budget_period_id": budget_period.id,
                "name": budget.name,
                "start_date": budget_period.start_date.to_string(),
                "end_date": budget_period.end_date.to_string(),
                "expense_type": budget.expense_type,
                "allocated": budget_period.allocated_amount,
                "spent": spent,
                "margin": budget_period.allocated_amount - spent,
            }))
        })
        .collect())
}

/// `withSum('budgetTransactions as spent', 'amount')`, for every period at once.
async fn spent_by_period(ids: Vec<Uuid>) -> laravel::Result<Vec<(Uuid, i64)>> {
    #[derive(db::FromRow)]
    struct Spent {
        budget_period_id: Uuid,
        spent: i64,
    }

    if ids.is_empty() {
        return Ok(Vec::new());
    }

    Ok(db::table("budget_transactions")
        .filter(col("budget_period_id").is_in(ids))
        .select((
            "budget_period_id",
            db::raw!("cast(sum(amount) as signed)").alias("spent"),
        ))
        .group_by(["budget_period_id"])
        .get::<Spent>()
        .await?
        .into_iter()
        .map(|row| (row.budget_period_id, row.spent))
        .collect())
}

/// The budget period types whose margins a range of this length reserves (`periodTypesFor`).
fn period_types_for(days: i64) -> Vec<BudgetPeriodType> {
    if days > MAX_QUARTER_DAYS {
        return vec![BudgetPeriodType::Yearly];
    }

    let mut types = vec![
        BudgetPeriodType::Weekly,
        BudgetPeriodType::Biweekly,
        BudgetPeriodType::Monthly,
    ];
    if days > MAX_MONTH_DAYS {
        types.push(BudgetPeriodType::Quarterly);
    }

    types
}

/// Expense-side spending in the range on what `block`'s budgets track, converted row by row as the
/// summary converts `expense`, so it is an exact part of it (`budgetedExpense`). The rows are the
/// ones the transactions list shows for the block.
async fn budgeted_expense(
    user: &User,
    period: Period,
    block: CashflowBlock,
    tracked: &TrackedIds,
) -> laravel::Result<i64> {
    if tracked.leave_empty(block) {
        return Ok(0);
    }
    let rows = cashflow_block::condition_tracking(tracked, block, user.id, period);
    let transactions = Transaction::query()
        .filter(rows & Transaction::not_deleted())
        .with(Transaction::account)
        .get()
        .await?;

    Ok(-converted_amounts(&transactions, &user.currency_code)
        .await?
        .into_iter()
        .sum::<i64>())
}
