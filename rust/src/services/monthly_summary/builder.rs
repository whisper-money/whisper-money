//! `App\Services\MonthlySummary\SummaryBuilder`: freezes one closed month into the payload every
//! surface reads from, with the same services the app itself uses, so the report cannot quote a
//! number the reader cannot find in the product. Everything is scoped by `user_id`.

use std::collections::BTreeMap;

use laravel::db::{self, AssertSqlSafe, col};
use laravel::model::ModelList;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::{as_float, as_int, has_data_for, has_history_before};
use crate::enums::{BankingConnectionStatus, CategoryType, RuleSuggestionStatus, SuggestionRunStatus};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{
    Account, BankingConnection, Budget, BudgetPeriod, MonthlySummary, SavingsGoal, SuggestionRun, Transaction, User,
    php_date,
};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::cashflow_aggregate;
use crate::services::category_spending::CategoryTree;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::net_worth;
use crate::services::savings_goals::monthly;
use crate::support::dates::{end_of_day, year_month};
use crate::support::money::{php_json_float, php_round, php_round_to};
use crate::support::ownership_share::OWNED_AMOUNT_SQL;

/// Months of history the payload carries: enough for a sparkline, a trend and a streak.
const HISTORY_MONTHS: i64 = 12;

/// A connection whose access expires within this many days is worth acting on this month.
const EXPIRY_WARNING_DAYS: i64 = 21;

/// One month's cashflow figures, keyed by `Y-m`, oldest first.
type Months = BTreeMap<String, Value>;

/// A category's spending in a month (`CategorySpendingService::forPeriod`'s rows).
struct Spent {
    category_id: Option<Uuid>,
    name: Option<String>,
    amount: i64,
}

/// The payload of the month holding `month` (`build`).
///
/// # Errors
///
/// Fails when anything the payload is made of can't be read.
pub async fn build(user: &User, month: Date, complete: bool) -> laravel::Result<Value> {
    let month = month.first_of_month();
    let currency = user.currency_code.as_str();
    let accounts = accounts_of(user).await?;
    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let lookup = BalanceLookup::for_accounts(&ids, months_before(month, HISTORY_MONTHS), month.last_of_month()).await?;
    let mut rates = ExchangeRates::default();
    let months = load_months(
        user,
        currency,
        months_before(month, HISTORY_MONTHS),
        month.last_of_month(),
    )
    .await?;
    let cashflow = cashflow_section(&months, month);
    let spent = cashflow["expense"].as_i64().unwrap_or(0);
    let current_spending = spending_in(user.id, month).await?;
    let previous_spending = spending_in(user.id, months_before(month, 1)).await?;

    Ok(json!({
        "period": year_month(month),
        "currency": currency,
        "generated_at": php_date::iso8601(laravel::now().timestamp()),
        "complete": complete,
        "has_history": has_history_before(user.id, month).await?,
        "net_worth": net_worth_section(user, &accounts, &lookup, month, &mut rates).await?,
        "cashflow": cashflow,
        "savings_rate_history": savings_rate_history(&months),
        "streak_months": streak_months(months.clone(), month, user).await?,
        "best_savings_rate_in_year": is_best_savings_rate(&months, month),
        "categories": categories_section(&current_spending, &previous_spending, spent),
        "biggest_drop": biggest_drop(&current_spending, &previous_spending),
        "invested": invested_section(&accounts, &lookup, month, currency, &mut rates).await?,
        "budgets": budgets_section(user, month).await?,
        "goal": goal_section(user, month).await?,
        "monthly_goals": monthly::summary_section(user, month).await?,
        "todos": todos_section(user, month).await?,
        "account_names": account_names(&accounts, month),
    }))
}

/// Last month's frozen percentage for the same goal, to spot a crossed decile
/// (`previousGoalPercent`).
///
/// # Errors
///
/// Fails when last month's summary can't be read.
pub async fn previous_goal_percent(user: &User, month: Date, goal_name: Option<&str>) -> laravel::Result<Option<f64>> {
    let Some(goal_name) = goal_name else {
        return Ok(None);
    };
    let previous = MonthlySummary::query()
        .filter(
            MonthlySummary::user_id.eq(user.id)
                & MonthlySummary::period.eq(year_month(months_before(month.first_of_month(), 1))),
        )
        .first()
        .await?;

    Ok(previous
        .filter(|summary| summary.figure("goal.name").as_str() == Some(goal_name))
        .map(|summary| as_float(summary.figure("goal.percent"))))
}

fn months_before(month: Date, months: i64) -> Date {
    month.saturating_sub(months.months())
}

/// Every account, archived ones included: each figure decides its own as-of date.
async fn accounts_of(user: &User) -> laravel::Result<Vec<Account>> {
    let mut accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .order_by(Account::id)
        .get()
        .await?;
    accounts.load(Account::bank).await?;

    Ok(accounts)
}

async fn load_months(user: &User, currency: &str, from: Date, to: Date) -> laravel::Result<Months> {
    Ok(cashflow_aggregate::for_months(user.id, None, currency, from, to)
        .await?
        .into_iter()
        .collect())
}

async fn net_worth_section(
    user: &User,
    accounts: &[Account],
    lookup: &BalanceLookup,
    month: Date,
    rates: &mut ExchangeRates,
) -> laravel::Result<Value> {
    let excluded = net_worth::excluded_types_for(user).await?;
    let mut history = Vec::new();
    for ago in (0..=HISTORY_MONTHS).rev() {
        let end = months_before(month, ago).last_of_month();
        let value =
            net_worth::total_at(accounts, lookup, end_of_day(end), &user.currency_code, &excluded, rates).await?;
        history.push((year_month(end), value));
    }

    let current = history.last().map_or(0, |(_, value)| *value);
    let previous = history.iter().rev().nth(1).map_or(0, |(_, value)| *value);
    let year_ago = history.first().map_or(0, |(_, value)| *value);

    Ok(json!({
        "current": current,
        "previous": previous,
        "diff": current - previous,
        "diff_percent": percent_change(previous, current),
        "year_percent": percent_change(year_ago, current),
        "history": history
            .into_iter()
            .map(|(month, value)| json!({ "month": month, "value": value }))
            .collect::<Vec<_>>(),
    }))
}

fn cashflow_section(months: &Months, month: Date) -> Value {
    let null = Value::Null;
    let current = months.get(&year_month(month)).unwrap_or(&null);
    let previous = months.get(&year_month(months_before(month, 1))).unwrap_or(&null);
    let figures = |summary: &Value| {
        json!({
            "income": as_int(&summary["income"]),
            "expense": as_int(&summary["expense"]),
            "net": as_int(&summary["net"]),
            "savings_rate": php_json_float(as_float(&summary["savings_rate"])),
        })
    };

    let mut section = figures(current);
    section["previous"] = figures(previous);
    section["expense_change_percent"] = percent_change(as_int(&previous["expense"]), as_int(&current["expense"]));

    section
}

fn savings_rate_history(months: &Months) -> Vec<Value> {
    months
        .iter()
        .map(|(month, summary)| json!({ "month": month, "rate": php_json_float(as_float(&summary["savings_rate"])) }))
        .collect()
}

/// Consecutive months ending at the closed one where more came in than went out. Past the
/// payload's window, older months are loaded a year at a time until one breaks the run or the
/// history runs out (`streakMonths`).
async fn streak_months(mut months: Months, month: Date, user: &User) -> laravel::Result<i64> {
    let mut streak = 0;
    let mut cursor = month;
    let mut loaded_from = months_before(month, HISTORY_MONTHS);

    loop {
        let Some(summary) = months.get(&year_month(cursor)) else {
            if !has_data_for(user.id, cursor).await? {
                break;
            }
            let earlier = load_months(
                user,
                &user.currency_code,
                months_before(loaded_from, HISTORY_MONTHS),
                months_before(loaded_from, 1).last_of_month(),
            )
            .await?;
            months.extend(earlier);
            loaded_from = months_before(loaded_from, HISTORY_MONTHS);
            continue;
        };

        if as_int(&summary["net"]) <= 0 {
            break;
        }
        streak += 1;
        cursor = months_before(cursor, 1);
    }

    Ok(streak)
}

#[allow(clippy::float_cmp, reason = "PHP compares the rates as they are")]
fn is_best_savings_rate(months: &Months, month: Date) -> bool {
    let key = year_month(month);
    let rate = months
        .get(&key)
        .map_or(0.0, |summary| as_float(&summary["savings_rate"]));
    if rate <= 0.0 || months.len() < 3 {
        return false;
    }

    months
        .iter()
        .all(|(candidate, summary)| *candidate == key || as_float(&summary["savings_rate"]) < rate)
}

/// What each expense category took in the month, rolled up to its root, positives only
/// (`CategorySpendingService::forPeriod`). Not converted, and estimates count.
async fn spending_in(user_id: Uuid, month: Date) -> laravel::Result<Vec<Spent>> {
    #[derive(laravel::db::FromRow)]
    struct Row {
        category_id: Uuid,
        total_amount: i64,
    }

    let rows: Vec<Row> = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .join(
            "categories",
            col("transactions.category_id").eq(col("categories.id"))
                & col("categories.type").eq(CategoryType::Expense)
                & col("categories.deleted_at").is_null(),
        )
        .filter(
            col("transactions.user_id").eq(user_id)
                & col("transactions.transaction_date").between(month.first_of_month(), month.last_of_month())
                & Transaction::without_archived_account_activity()
                & Transaction::not_deleted(),
        )
        .select((
            col("transactions.category_id"),
            db::raw!(AssertSqlSafe(format!("cast(sum({OWNED_AMOUNT_SQL}) as signed)"))).alias("total_amount"),
        ))
        .group_by(["transactions.category_id"])
        .get()
        .await?;
    let per_category: Vec<(Uuid, i64)> = rows.iter().map(|row| (row.category_id, -row.total_amount)).collect();

    Ok(CategoryTree::of(user_id)
        .await?
        .roll_up(&per_category, None)
        .into_iter()
        .filter(|node| node.amount > 0)
        .map(|node| Spent {
            category_id: node.category_id,
            name: node.category["name"].as_str().map(str::to_owned),
            amount: node.amount,
        })
        .collect())
}

/// The amounts in descending order, ties kept in the order they came (`sortByDesc`).
fn ranked<T>(items: impl IntoIterator<Item = T>, key: impl Fn(&T) -> i64) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort_by_key(|item| std::cmp::Reverse(key(item)));
    items
}

fn amount_for(spending: &[Spent], category_id: Option<Uuid>) -> i64 {
    spending
        .iter()
        .find(|spent| spent.category_id == category_id)
        .map_or(0, |spent| spent.amount)
}

/// The three biggest categories, against the month's whole expense side, which counts what has
/// no category too (`categoriesSection`).
fn categories_section(current: &[Spent], previous: &[Spent], spent: i64) -> Value {
    let top: Vec<&Spent> = ranked(current, |spent| spent.amount).into_iter().take(3).collect();
    let top_amount: i64 = top.iter().map(|spent| spent.amount).sum();
    let rows: Vec<Value> = top
        .iter()
        .map(|item| {
            let previous_amount = amount_for(previous, item.category_id);
            json!({
                "name": item.name,
                "amount": item.amount,
                "share": share(item.amount, spent),
                "previous_amount": previous_amount,
                "change_percent": percent_change(previous_amount, item.amount),
            })
        })
        .collect();

    json!({
        "total": spent,
        "count": current.len(),
        "top": rows,
        "top_share": share(top_amount, spent),
    })
}

/// The category that fell the most in money, not in percent (`biggestDrop`).
fn biggest_drop(current: &[Spent], previous: &[Spent]) -> Value {
    let drops = current
        .iter()
        .map(|item| (item, amount_for(previous, item.category_id)))
        .filter(|(item, before)| *before > item.amount && *before > 0);

    ranked(drops, |(item, before)| before - item.amount)
        .first()
        .map_or(Value::Null, |(item, before)| {
            json!({
                "name": item.name,
                "amount": item.amount,
                "previous_amount": before,
                "change_percent": percent_change(*before, item.amount),
            })
        })
}

/// What the investment accounts were paid in and are worth, in the reader's currency. An emptied
/// account is left out: its last invested amount is carried forward over a zero balance
/// (`investedSection`).
async fn invested_section(
    accounts: &[Account],
    lookup: &BalanceLookup,
    month: Date,
    currency: &str,
    rates: &mut ExchangeRates,
) -> laravel::Result<Value> {
    let end = month.last_of_month();
    let (mut contributed, mut value) = (0, 0);
    for account in accounts {
        if !account.r#type.supports_invested_amount() || account.is_archived_on(end_of_month(month)) {
            continue;
        }
        let balance = lookup.balance_at(account.id, end);
        let Some(invested) = lookup.invested_amount_at(account.id, end) else {
            continue;
        };
        if balance == 0 {
            continue;
        }

        contributed += rates.convert(&account.currency_code, currency, invested, end).await?;
        value += rates.convert(&account.currency_code, currency, balance, end).await?;
    }

    if contributed == 0 {
        return Ok(Value::Null);
    }

    Ok(json!({ "contributed": contributed, "value": value, "gain": value - contributed, "currency": currency }))
}

fn end_of_month(month: Date) -> laravel::time::Timestamp {
    crate::support::dates::utc(end_of_day(month.last_of_month()))
}

/// The budgets judged on the periods that sit entirely inside the month, counted by budget
/// (`budgetsSection`).
async fn budgets_section(user: &User, month: Date) -> laravel::Result<Value> {
    let budgets = db::table("budgets")
        .filter(Budget::user_id.eq(user.id) & Budget::not_archived() & Budget::not_deleted())
        .select(["id"]);
    let mut periods = BudgetPeriod::query()
        .filter(
            BudgetPeriod::budget_id.is_in(budgets)
                & col("start_date").date().ge(month.first_of_month())
                & col("end_date").date().le(month.last_of_month()),
        )
        .get()
        .await?;
    periods.load(BudgetPeriod::budget).await?;

    let mut grouped: Vec<(Uuid, Option<String>, i64)> = Vec::new();
    for period in &periods {
        let over = (period.spent_amount().await? - period.allocated_amount).max(0);
        match grouped
            .iter_mut()
            .find(|(budget_id, ..)| *budget_id == period.budget_id)
        {
            Some((.., total)) => *total += over,
            None => grouped.push((
                period.budget_id,
                period.budget.try_loaded().map(|budget| budget.name.clone()),
                over,
            )),
        }
    }

    let overspent: Vec<Value> = grouped
        .iter()
        .filter(|(.., over)| *over > 0)
        .map(|(_, name, over)| json!({ "name": name, "over_by": over }))
        .collect();

    Ok(json!({
        "total": grouped.len(),
        "met": grouped.len() - overspent.len(),
        "overspent": overspent,
    }))
}

/// The one-off goal furthest along, with its three-month pace and when that pace lands it
/// (`goalSection`).
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
async fn goal_section(user: &User, month: Date) -> laravel::Result<Value> {
    let mut goals = SavingsGoal::query()
        .filter(
            SavingsGoal::user_id.eq(user.id)
                & SavingsGoal::one_off()
                & SavingsGoal::not_archived()
                & SavingsGoal::not_deleted()
                & SavingsGoal::target_amount.gt(0),
        )
        .get()
        .await?;
    goals.load(SavingsGoal::label).await?;

    let mut furthest: Option<(SavingsGoal, i64, f64)> = None;
    for goal in goals {
        let saved = goal.saved_amount_in_cents().await?;
        let progress = saved as f64 / goal.target_amount.max(1) as f64;
        if furthest.as_ref().is_none_or(|(.., best)| progress > *best) {
            furthest = Some((goal, saved, progress));
        }
    }
    let Some((goal, saved, _)) = furthest else {
        return Ok(Value::Null);
    };

    let target = goal.target_amount;
    let pace = goal_pace(&goal, month).await?;
    let percent = (saved as f64 / target as f64 * 100.0).min(100.0);

    Ok(json!({
        "name": goal.name,
        "saved": saved,
        "target": target,
        "percent": php_json_float(php_round_to(percent, 1)),
        "monthly_pace": pace,
        "eta_month": goal_eta(month, target - saved, pace),
    }))
}

/// The average monthly contribution over the three months ending with the closed one; zero for a
/// goal without a label (`goalPace`).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "minor units fit an f64"
)]
async fn goal_pace(goal: &SavingsGoal, month: Date) -> laravel::Result<i64> {
    let (Some(label_id), Some(_)) = (goal.label_id, goal.label.as_ref()) else {
        return Ok(0);
    };
    let contributed =
        SavingsGoal::contributed_between(label_id, months_before(month, 2), month.last_of_month()).await?;

    Ok(php_round(contributed.unwrap_or(0).max(0) as f64 / 3.0) as i64)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "minor units fit an f64"
)]
fn goal_eta(month: Date, remaining: i64, pace: i64) -> Option<String> {
    if remaining <= 0 || pace <= 0 {
        return None;
    }

    let months = (remaining as f64 / pace as f64).ceil() as i64;

    (months <= 36).then(|| year_month(month.saturating_add(months.months())))
}

async fn todos_section(user: &User, month: Date) -> laravel::Result<Value> {
    #[derive(laravel::db::FromRow)]
    struct Uncategorised {
        total: i64,
        amount: i64,
    }

    let uncategorised: Option<Uncategorised> = db::table("transactions")
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::category_id.is_null()
                & Transaction::transaction_date.between(month.first_of_month(), month.last_of_month()),
        )
        .select((
            db::raw!("count(*)").alias("total"),
            db::raw!("cast(coalesce(sum(abs(amount)), 0) as signed)").alias("amount"),
        ))
        .first()
        .await?;
    let (count, amount) = uncategorised.map_or((0, 0), |row| (row.total, row.amount));

    Ok(json!({
        "uncategorised": { "count": count, "amount": amount },
        "rule_suggestions": pending_rule_suggestions(user).await?,
        "expiring_connections": expiring_connections(user).await?,
    }))
}

/// The suggestions of the latest completed run still waiting on the user, with how many
/// transactions they match (`pendingRuleSuggestions`).
async fn pending_rule_suggestions(user: &User) -> laravel::Result<Value> {
    #[derive(laravel::db::FromRow)]
    struct Pending {
        total: i64,
        transactions: i64,
    }

    let run = SuggestionRun::query()
        .filter(SuggestionRun::user_id.eq(user.id) & SuggestionRun::status.eq(SuggestionRunStatus::Completed))
        .order_by(SuggestionRun::created_at.desc())
        .first()
        .await?;
    let Some(run) = run else {
        return Ok(json!({ "count": 0, "transactions": 0 }));
    };

    let pending: Option<Pending> = db::table("rule_suggestions")
        .filter(col("suggestion_run_id").eq(run.id) & col("status").eq(RuleSuggestionStatus::Pending))
        .select((
            db::raw!("count(*)").alias("total"),
            db::raw!("cast(coalesce(sum(group_size), 0) as signed)").alias("transactions"),
        ))
        .first()
        .await?;
    let (count, transactions) = pending.map_or((0, 0), |row| (row.total, row.transactions));

    Ok(json!({ "count": count, "transactions": transactions }))
}

/// The active connections whose access runs out within three weeks (`expiringConnections`).
async fn expiring_connections(user: &User) -> laravel::Result<Vec<Value>> {
    let now = laravel::now().timestamp();
    let until = now.saturating_add((EXPIRY_WARNING_DAYS * 24).hours()).unwrap_or(now);
    let connections = BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(user.id)
                & BankingConnection::not_deleted()
                & BankingConnection::status.eq(BankingConnectionStatus::Active)
                & BankingConnection::valid_until.is_not_null()
                & BankingConnection::valid_until.between(now, until),
        )
        .get()
        .await?;

    Ok(connections
        .iter()
        .map(|connection| {
            let seconds = connection
                .valid_until
                .map_or(0, |valid_until| valid_until.as_second() - now.as_second());
            json!({ "bank": connection.aspsp_name, "days": (seconds / 86_400).max(0) })
        })
        .collect())
}

/// Bank and account names for the analysis, without the accounts archived by the end of the
/// month (`accountNames`).
fn account_names(accounts: &[Account], month: Date) -> Vec<String> {
    accounts
        .iter()
        .filter(|account| !account.is_archived_on(end_of_month(month)))
        .map(|account| {
            let bank = account
                .bank
                .as_ref()
                .map(|bank| bank.name.as_str())
                .filter(|name| !name.is_empty() && *name != "0");
            let name = bank.map_or_else(|| account.name.clone(), |bank| format!("{bank} · {}", account.name));
            name.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).to_owned()
        })
        .collect()
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn share(part: i64, total: i64) -> Value {
    php_json_float(if total > 0 {
        php_round_to(part as f64 / total as f64 * 100.0, 1)
    } else {
        0.0
    })
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn percent_change(from: i64, to: i64) -> Value {
    php_json_float(if from == 0 {
        0.0
    } else {
        php_round_to((to - from) as f64 / from.abs() as f64 * 100.0, 1)
    })
}
