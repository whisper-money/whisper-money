//! `App\Services\CashflowAnalyticsService`: the cashflow screen's figures for one user's whole
//! account. The summary of a period against the one before it, the sankey of where the money came
//! from and went, the monthly trend and the per-category breakdown.

use std::collections::HashMap;

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::CategoryType;
use crate::http::handlers::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Transaction, User};
use crate::services::cashflow_aggregate::{self, CashflowAggregate, cashflow_side_of};
use crate::services::cashflow_budget_reserve;
use crate::services::category_spending::{CategoryTree, Node};
use crate::services::period::Period;
use crate::support::dates::{month_starts, year_month};
use crate::support::money::{php_json_float, php_round_to};

/// The longest trend there is: a longer range keeps its most recent months.
pub const MAX_TREND_MONTHS: i32 = 24;

/// A breakdown or sankey row before it is written out.
struct Row {
    category_id: Option<Uuid>,
    category: Value,
    amount: i64,
    has_children: bool,
    is_direct: bool,
}

impl Row {
    fn of(node: &Node, amount: i64) -> Self {
        Self {
            category_id: node.category_id,
            category: node.category.clone(),
            amount,
            has_children: node.has_children,
            is_direct: node.is_direct,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "category_id": self.category_id,
            "category": self.category,
            "amount": self.amount,
            "has_children": self.has_children,
            "is_direct": self.is_direct,
        })
    }

    /// `onlyIn`'s key, the frontend's `breakdownRowKey()`: a parent's direct row shares its id.
    fn key(&self) -> (Option<Uuid>, bool) {
        (self.category_id, self.is_direct)
    }
}

/// The summary, the sankey and the trend of the whole months the period touches, as the public API
/// and the MCP read them (`forRange`): `{summary, sankey, trend: {data}}`.
///
/// # Errors
///
/// Fails when the transactions, budgets or exchange rates can't be read.
pub async fn for_range(user: &User, period: Period) -> laravel::Result<Value> {
    let (first, last) = (period.from.date().first_of_month(), period.to.date().last_of_month());

    let mut trend = trend(user, first, last, None).await?;
    let next = last.saturating_add(1.day());
    if period.ahead() > 0 && first <= next {
        // The month after the last starts, on `from`'s clock, before the last ends on `to`'s.
        let month = year_month(next);
        trend.push(json!({ "month": month, "income": 0, "expense": 0, "net": 0 }));
    }

    Ok(json!({
        "summary": summary(user, period).await?,
        "sankey": sankey(user, period, None, None).await?,
        "trend": { "data": trend },
    }))
}

/// The period's summary next to the previous one's (`summary`). Both carry the expense split by
/// budget; only the current one carries what budgets still reserve.
///
/// # Errors
///
/// Fails when the rows, the budgets or the rates can't be read.
pub async fn summary(user: &User, period: Period) -> laravel::Result<Value> {
    let previous = period.previous();
    let mut summaries = cashflow_aggregate::summary(user.id, &user.currency_code, period, previous).await?;

    let expense = |side: &str, summaries: &Value| summaries[side]["expense"].as_i64().unwrap_or(0);
    let reserve = cashflow_budget_reserve::for_period(user, period, expense("current", &summaries)).await?;
    let split = cashflow_budget_reserve::expense_split(user, previous, expense("previous", &summaries)).await?;
    if let Some(current) = summaries["current"].as_object_mut() {
        current.extend(reserve);
    }
    if let Some(previous) = summaries["previous"].as_object_mut() {
        previous.extend(split);
    }

    Ok(summaries)
}

/// Where the money came from and went (`sankey`), split by the sign of each category's net, not
/// its type: a refund booked to an expense category nets positive and crosses over to the income
/// side. With `isolated`, only that category and its subcategories.
///
/// # Errors
///
/// Fails when the rows, the categories or the rates can't be read.
pub async fn sankey(
    user: &User,
    period: Period,
    drill_parent_id: Option<Uuid>,
    isolated: Option<Uuid>,
) -> laravel::Result<Value> {
    let ids = isolated_ids(user, isolated).await?;
    let aggregates = aggregates_for_period(user, period, ids).await?;
    let tree = CategoryTree::of(user.id).await?;
    let netted = net_by_category(
        aggregates
            .iter()
            .filter(|aggregate| aggregate.cashflow_side().is_some()),
    );
    let mut rolled_up = tree.roll_up(&netted, drill_parent_id);
    // A deleted category's money rolls up as uncategorized, shown as the first such category.
    let orphan = match netted.iter().find(|(id, _)| tree.get(*id).is_none()) {
        Some((id, _)) => Category::query().filter(Category::id.eq(*id)).first().await?,
        None => None,
    };
    if let Some(orphan) = &orphan
        && let Some(node) = rolled_up.iter_mut().find(|node| node.category_id.is_none())
    {
        node.category = serde_json::to_value(orphan)?;
    }

    let column = |side: CategoryType| {
        let mut rows: Vec<Row> = rolled_up
            .iter()
            .filter(|node| matches_side(node.amount, side))
            .map(|node| {
                let mut row = Row::of(node, node.amount.abs());
                if drill_parent_id.is_none() {
                    label_crossover(&tree, orphan.as_ref(), &mut row, side);
                }
                row
            })
            .collect();
        append_uncategorized(&mut rows, &aggregates, side, drill_parent_id);
        rows
    };
    let income = column(CategoryType::Income);
    let expense = column(CategoryType::Expense);
    let total = |rows: &[Row]| rows.iter().map(|row| row.amount).sum::<i64>();

    Ok(json!({
        "income_categories": income.iter().map(Row::to_json).collect::<Vec<_>>(),
        "expense_categories": expense.iter().map(Row::to_json).collect::<Vec<_>>(),
        "total_income": total(&income),
        "total_expense": total(&expense),
    }))
}

/// Income, expense and net per month from `start`'s month to `end`'s, at most the last
/// [`MAX_TREND_MONTHS`] of them (`trend`). Signed, so a refund lowers its month's bar. `start`
/// must be a 1st.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn trend(user: &User, start: Date, end: Date, isolated: Option<Uuid>) -> laravel::Result<Vec<Value>> {
    let earliest = end
        .first_of_month()
        .saturating_sub(i64::from(MAX_TREND_MONTHS - 1).months());
    let start = start.max(earliest);

    let window = owned_within(user, Period::new(start, end), isolated_ids(user, isolated).await?);
    let mut months = cashflow_aggregate::by_month(window, &user.currency_code).await?;

    Ok(month_starts(start, end)
        .map(|month| {
            let key = year_month(month);
            let aggregates = months.remove(&key).unwrap_or_default();
            let income = trend_total(&aggregates, CategoryType::Income);
            let expense = trend_total(&aggregates, CategoryType::Expense);
            json!({ "month": key, "income": income, "expense": expense, "net": income - expense })
        })
        .collect())
}

/// One side's categories in the period, each with its share and its amount in the previous
/// period, largest first (`breakdown`). With `include_previous_only`, the categories that only had
/// money in the previous period are listed too, at zero.
///
/// # Errors
///
/// Fails when the rows, the categories or the rates can't be read.
pub async fn breakdown(
    user: &User,
    period: Period,
    side: CategoryType,
    drill_parent_id: Option<Uuid>,
    include_previous_only: bool,
) -> laravel::Result<Value> {
    let previous_period = period.previous();
    let tree = CategoryTree::of(user.id).await?;
    let mut current = category_breakdown(user, &tree, period, side, drill_parent_id).await?;
    let previous = category_breakdown(user, &tree, previous_period, side, drill_parent_id).await?;

    if include_previous_only {
        let only_previous: Vec<Row> = previous
            .iter()
            .filter(|row| !current.iter().any(|other| other.key() == row.key()))
            .map(|row| Row {
                category: row.category.clone(),
                amount: 0,
                ..*row
            })
            .collect();
        current.extend(only_previous);
    }

    let total: i64 = current.iter().map(|row| row.amount).sum();
    let previous_total: i64 = previous.iter().map(|row| row.amount).sum();
    current.sort_by_key(|row| std::cmp::Reverse(row.amount));

    let data: Vec<Value> = current
        .iter()
        .map(|row| {
            let previous_amount = previous
                .iter()
                .find(|earlier| earlier.category_id == row.category_id)
                .map_or(0, |earlier| earlier.amount);
            json!({
                "category": row.category,
                "category_id": row.category_id,
                "amount": row.amount,
                "percentage": percentage(row.amount, total),
                "previous_amount": previous_amount,
                "has_children": row.has_children,
                "is_direct": row.is_direct,
            })
        })
        .collect();

    Ok(json!({
        "data": data,
        "total": total,
        "previous_total": previous_total,
        "previous_period": date_strings(previous_period),
    }))
}

/// One category with its subcategories in a period against the one before it
/// (`categoryComparison`): what it added up to on its own cashflow side, how many transactions it
/// holds, and which range "before" was.
///
/// # Errors
///
/// Fails when the rows, the categories or the rates can't be read.
pub async fn category_comparison(user: &User, period: Period, category: &Category) -> laravel::Result<Value> {
    let previous = period.previous();
    let ids = Category::expand(user.id, &[category.id]).await?;
    let side = cashflow_side_of(category.r#type, category.cashflow_direction).unwrap_or(CategoryType::Expense);

    let amount_in = async |range: Period| -> laravel::Result<i64> {
        let aggregates = aggregates_for_period(user, range, Some(ids.clone())).await?;
        Ok(orient_to_side(CashflowAggregate::total(&aggregates), side))
    };
    let transactions_count = Transaction::query()
        .filter(owned_within(user, period, Some(ids.clone())) & Transaction::not_deleted())
        .count()
        .await?;

    Ok(json!({
        "category_id": category.id,
        "name": category.name,
        "amount": amount_in(period).await?,
        "previous_amount": amount_in(previous).await?,
        "transactions_count": transactions_count,
        "previous_period": date_strings(previous),
    }))
}

/// `toDateStrings()`.
fn date_strings(period: Period) -> Value {
    json!({ "from": period.from.date().to_string(), "to": period.to.date().to_string() })
}

/// `round($amount / $total * 100, 1)`, or PHP's integer `0` without a positive total.
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn percentage(amount: i64, total: i64) -> Value {
    if total <= 0 {
        return json!(0);
    }

    php_json_float(php_round_to(amount as f64 / total as f64 * 100.0, 1))
}

/// One side's rows: the side's categories netted and rolled up, oriented so that money moving the
/// side's way is positive, then the uncategorized row (`getCategoryBreakdown`).
async fn category_breakdown(
    user: &User,
    tree: &CategoryTree,
    period: Period,
    side: CategoryType,
    drill_parent_id: Option<Uuid>,
) -> laravel::Result<Vec<Row>> {
    let aggregates = aggregates_for_period(user, period, None).await?;
    let netted = net_by_category(
        aggregates
            .iter()
            .filter(|aggregate| aggregate.category_type == Some(side)),
    );
    let mut rows: Vec<Row> = tree
        .roll_up(&netted, drill_parent_id)
        .iter()
        .map(|node| Row::of(node, orient_to_side(node.amount, side)))
        .collect();
    append_uncategorized(&mut rows, &aggregates, side, drill_parent_id);

    Ok(rows)
}

/// The window's groups without the savings and investment legs on a set-aside account, which the
/// leg on the other account already counts (`aggregatesForPeriod`).
async fn aggregates_for_period(
    user: &User,
    period: Period,
    category_ids: Option<Vec<Uuid>>,
) -> laravel::Result<Vec<CashflowAggregate>> {
    let mut aggregates =
        cashflow_aggregate::aggregate(owned_within(user, period, category_ids), &user.currency_code).await?;
    aggregates.retain(|aggregate| !aggregate.is_set_aside_account_leg());

    Ok(aggregates)
}

/// The user's rows dated in the period, in those categories when given (`ownedWithin`).
fn owned_within(user: &User, period: Period, category_ids: Option<Vec<Uuid>>) -> laravel::db::Condition {
    let mut window = Transaction::user_id.eq(user.id) & period.transactions();
    if let Some(ids) = category_ids {
        window &= Transaction::category_id.is_in(ids);
    }

    window
}

/// The isolated category with its subcategories (`isolatedIds`).
async fn isolated_ids(user: &User, category_id: Option<Uuid>) -> laravel::Result<Option<Vec<Uuid>>> {
    match category_id {
        Some(id) => Ok(Some(Category::expand(user.id, &[id]).await?)),
        None => Ok(None),
    }
}

/// The categorized groups netted into one signed amount per category, in first-seen order
/// (`netAmountsByCategory`).
fn net_by_category<'a>(aggregates: impl Iterator<Item = &'a CashflowAggregate>) -> Vec<(Uuid, i64)> {
    let mut positions: HashMap<Uuid, usize> = HashMap::new();
    let mut netted: Vec<(Uuid, i64)> = Vec::new();
    for aggregate in aggregates {
        let Some(id) = aggregate.category_id else {
            continue;
        };
        match positions.get(&id) {
            Some(&position) => netted[position].1 += aggregate.amount,
            None => {
                positions.insert(id, netted.len());
                netted.push((id, aggregate.amount));
            }
        }
    }

    netted
}

/// A trend month's side (`trendTotal`): an uncategorized row counts on the side its sign points at.
fn trend_total(aggregates: &[CashflowAggregate], side: CategoryType) -> i64 {
    aggregates
        .iter()
        .filter(|aggregate| match side {
            CategoryType::Income => aggregate.is_income_side(),
            _ => aggregate.is_expense_side(),
        })
        .map(|aggregate| match aggregate.category_id {
            None => aggregate.amount.abs(),
            Some(_) => orient_to_side(aggregate.amount, side),
        })
        .sum()
}

/// Renames a top-level row that ended up on the other side of the one its category belongs to, so
/// the sankey states the crossover in words instead of drawing a flow backwards (`labelCrossover`).
fn label_crossover(tree: &CategoryTree, orphan: Option<&Category>, row: &mut Row, side: CategoryType) {
    let category = match row.category_id {
        Some(id) => tree.get(id),
        None => orphan,
    };
    let Some(category) = category else {
        return;
    };
    let natural_side = cashflow_side_of(category.r#type, category.cashflow_direction);
    if natural_side.is_none() || natural_side == Some(side) {
        return;
    }

    let template = if side == CategoryType::Expense {
        ":name (reversal)"
    } else if category.r#type.is_set_aside() {
        ":name (withdrawal)"
    } else {
        ":name (refund)"
    };
    if let Some(shown) = row.category.as_object_mut() {
        shown.insert(
            "name".to_owned(),
            Value::String(translate(template).replace(":name", &category.name)),
        );
    }
}

/// Appends the transactions with no category as one "Unknown" row, top level only
/// (`appendUncategorized`). Split by each row's sign rather than netted: with no category there is
/// nothing for a refund to net against.
fn append_uncategorized(
    rows: &mut Vec<Row>,
    aggregates: &[CashflowAggregate],
    side: CategoryType,
    drill_parent_id: Option<Uuid>,
) {
    let total = CashflowAggregate::total(
        aggregates
            .iter()
            .filter(|aggregate| aggregate.category_id.is_none() && matches_side(aggregate.sign, side)),
    );
    if drill_parent_id.is_some() || total == 0 {
        return;
    }

    let name = if side == CategoryType::Income {
        "Unknown Income"
    } else {
        "Unknown Expense"
    };
    rows.push(Row {
        category_id: None,
        category: json!({
            "id": null,
            "name": translate(name),
            "type": side,
            "color": "gray",
            "icon": "HelpCircle",
        }),
        amount: total.abs(),
        has_children: false,
        is_direct: false,
    });
}

/// A signed net as `side` reads it: positive means the money moved the way that side expects
/// (`orientToSide`).
fn orient_to_side(amount: i64, side: CategoryType) -> i64 {
    if side == CategoryType::Income { amount } else { -amount }
}

/// `amountMatchesSide`.
fn matches_side(amount: i64, side: CategoryType) -> bool {
    orient_to_side(amount, side) > 0
}
