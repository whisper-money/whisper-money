//! `App\Http\Controllers\Api\TransactionAnalysisController`: the analysis drawer of the
//! transactions page, over the rows the page's filters match. Every figure is in the user's
//! currency at the owner's share, refunds netted against their own side.

use std::collections::HashMap;
use std::hash::Hash;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::http::handlers::{private, translate};
use crate::models::{Account, Label, Transaction, User};
use crate::services::category_spending::{CategoryTree, Shown};
use crate::services::transaction_currency::{converted_amounts, live_account};
use crate::services::transaction_filters::{ListQuery, TransactionFilters};

/// Up to this many days apart, the chart has a bucket a day; beyond, a bucket a month.
const DAILY_BUCKET_MAX_DAYS: i32 = 62;

/// The drawer lists the five biggest expenses and can reveal the rest: ten covers both.
const LARGEST_EXPENSES_LIMIT: usize = 10;

/// A matching row with its amount converted.
struct Row {
    transaction: Transaction,
    amount: i64,
}

// @parity route:GET /api/transactions/analysis
pub async fn summary(request: Request) -> laravel::Result<Response> {
    let user: User = request.user().await?.or_abort(401)?;
    let ListQuery { filters, .. } = ListQuery::from_request(&request, user.id).await?;
    let currency = user.currency_code.as_str();

    // PHP reads the rows unordered; the primary key is the order MySQL hands them over in.
    let transactions = Transaction::query()
        .filter(filters.matching().await?)
        .with((
            Transaction::account.with(Account::bank),
            Transaction::category,
            Transaction::labels,
        ))
        .order_by(Transaction::id)
        .get()
        .await?;
    let amounts = converted_amounts(&transactions, currency).await?;
    let rows: Vec<Row> = transactions
        .into_iter()
        .zip(amounts)
        .map(|(transaction, amount)| Row { transaction, amount })
        .collect();

    let by_category = category_breakdown(&rows, user.id, drill_parent_id(&filters)).await?;
    let by_tag = tag_breakdown(&rows);
    let by_payee = payee_breakdown(&rows);
    let by_account = account_breakdown(&rows);

    let body = json!({
        "currency": currency,
        "summary": summary_totals(&rows),
        "distinct_category_count": by_category.len(),
        "by_category": by_category,
        "distinct_label_count": by_tag.len(),
        "by_tag": by_tag,
        "distinct_payee_count": by_payee.len(),
        "by_payee": by_payee,
        "distinct_account_count": by_account.len(),
        "by_account": by_account,
        "largest_expenses": largest_expenses(&rows),
        "over_time": over_time(&rows),
    });

    Ok(private(Json(body).into_response()))
}

fn expense_side(rows: &[Row]) -> impl Iterator<Item = &Row> {
    rows.iter().filter(|row| row.transaction.is_expense_side())
}

fn summary_totals(rows: &[Row]) -> Value {
    let mut income = 0;
    let mut expense = 0;
    for row in rows {
        if row.transaction.is_income_side() {
            income += row.amount;
        } else if row.transaction.is_expense_side() {
            expense += row.amount;
        }
    }
    let expense = -expense;
    let days = span_in_days(rows);

    json!({
        "income": income,
        "expense": expense,
        "net": income - expense,
        "count": rows.len(),
        "days": days,
        "average_expense_per_day": if days > 0 { expense / days } else { expense },
        "first_date": first_and_last(rows).map(|(first, _)| first.to_string()),
    })
}

/// The category the breakdown drills into: the one real category the filter narrows to. A label
/// filter ORs in rows from outside its subtree, so it keeps the top-level rollup.
fn drill_parent_id(filters: &TransactionFilters) -> Option<Uuid> {
    if !filters.label_ids.is_empty() {
        return None;
    }

    let [id] = filters
        .category_ids
        .iter()
        .filter(|id| *id != "uncategorized")
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };

    // PHP compares the id as written: one that isn't a stored id drills into nothing.
    Some(
        Uuid::parse_str(id)
            .ok()
            .filter(|uuid| uuid.to_string() == *id)
            .unwrap_or_else(Uuid::nil),
    )
}

/// Expenses by top-level category, or by the drilled category's children, the level below nested.
/// Signed: a category refunds net below zero stays, so the rows reconcile with the summary.
async fn category_breakdown(rows: &[Row], user_id: Uuid, drill_parent_id: Option<Uuid>) -> laravel::Result<Vec<Value>> {
    let mut per_category = Tally::default();
    let mut uncategorized = 0;
    for row in expense_side(rows) {
        let Some(id) = row.transaction.category_id else {
            uncategorized -= row.amount;
            continue;
        };
        per_category.add(id, -row.amount, || id);
    }

    let shown = |category: &Shown, amount: i64| {
        json!({
            "category_id": category.id,
            "name": category.name,
            "color": category.color,
            "icon": category.icon,
            "amount": amount,
        })
    };
    let mut breakdown: Vec<(i64, Value)> = CategoryTree::of(user_id)
        .await?
        .spending_breakdown(
            &per_category
                .groups
                .into_iter()
                .map(|(amount, id)| (id, amount))
                .collect::<Vec<_>>(),
            drill_parent_id,
        )
        .into_iter()
        .map(|row| {
            let mut node = shown(&row.category, row.amount);
            node["children"] = row
                .children
                .iter()
                .map(|(child, amount)| shown(child, *amount))
                .collect();
            (row.amount, node)
        })
        .collect();

    if uncategorized > 0 {
        breakdown.push((
            uncategorized,
            json!({
                "category_id": null,
                "name": translate("Uncategorized"),
                "color": "gray",
                "icon": "HelpCircle",
                "amount": uncategorized,
                "children": [],
            }),
        ));
    }

    Ok(ranked(breakdown.into_iter().filter(|(amount, _)| *amount != 0)))
}

/// Spending by label: a row counts towards every label it carries.
fn tag_breakdown(rows: &[Row]) -> Vec<Value> {
    let mut totals = Tally::default();
    for row in expense_side(rows) {
        for label in row.transaction.labels.try_loaded().into_iter().flatten() {
            totals.add(label.id, -row.amount, || label_json(label));
        }
    }

    positive(totals)
}

/// Expenses by the creditor paid, rows without one left out.
fn payee_breakdown(rows: &[Row]) -> Vec<Value> {
    let mut totals = Tally::default();
    for row in expense_side(rows) {
        let name = php_trim(row.transaction.creditor_name.as_deref().unwrap_or_default());
        if name.is_empty() {
            continue;
        }
        totals.add(name.to_owned(), -row.amount, || json!({ "name": name }));
    }

    positive(totals)
}

/// Expenses by the account that funded them.
fn account_breakdown(rows: &[Row]) -> Vec<Value> {
    let mut totals = Tally::default();
    for row in expense_side(rows) {
        // PHP fails on a row whose account was deleted; a live row never has one.
        let Some(account) = live_account(&row.transaction) else {
            continue;
        };
        totals.add(
            account.id,
            -row.amount,
            || json!({ "id": account.id, "name": account.name, "bank": bank(account) }),
        );
    }

    positive(totals)
}

/// Totals by key, in the order the keys first came: that order breaks `sortByDesc`'s ties as
/// PHP's arrays do.
struct Tally<K, T> {
    groups: Vec<(i64, T)>,
    positions: HashMap<K, usize>,
}

impl<K, T> Default for Tally<K, T> {
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            positions: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash, T> Tally<K, T> {
    /// Adds `amount` to `key`'s group, made with `node` the first time.
    fn add(&mut self, key: K, amount: i64, node: impl FnOnce() -> T) {
        match self.positions.get(&key) {
            Some(&position) => self.groups[position].0 += amount,
            None => {
                self.positions.insert(key, self.groups.len());
                self.groups.push((amount, node()));
            }
        }
    }
}

fn label_json(label: &Label) -> Value {
    json!({ "id": label.id, "name": label.name, "color": label.color })
}

/// The groups that added up to more than zero, richest first, each with its `amount`.
fn positive<K>(totals: Tally<K, Value>) -> Vec<Value> {
    ranked(
        totals
            .groups
            .into_iter()
            .filter(|(amount, _)| *amount > 0)
            .map(|(amount, mut node)| {
                node["amount"] = json!(amount);
                (amount, node)
            }),
    )
}

/// Richest first, ties in the order they came (`sortByDesc`).
fn ranked(rows: impl Iterator<Item = (i64, Value)>) -> Vec<Value> {
    let mut rows: Vec<(i64, Value)> = rows.collect();
    rows.sort_by_key(|(amount, _)| std::cmp::Reverse(*amount));
    rows.into_iter().map(|(_, node)| node).collect()
}

fn bank(account: &Account) -> Value {
    account
        .bank
        .try_loaded()
        .and_then(Option::as_ref)
        .map_or(Value::Null, |bank| json!({ "name": bank.name, "logo": bank.logo }))
}

/// The biggest single expenses, richest first, with what the table shows of each.
fn largest_expenses(rows: &[Row]) -> Vec<Value> {
    let mut expenses: Vec<&Row> = expense_side(rows).filter(|row| row.transaction.amount < 0).collect();
    expenses.sort_by_key(|row| row.amount);

    expenses
        .into_iter()
        .take(LARGEST_EXPENSES_LIMIT)
        .map(|row| {
            let transaction = &row.transaction;
            let category = transaction.category.try_loaded().and_then(Option::as_ref);
            let account = live_account(transaction);
            let labels: Vec<Value> = transaction
                .labels
                .try_loaded()
                .into_iter()
                .flatten()
                .map(label_json)
                .collect();
            json!({
                "id": transaction.id,
                "date": transaction.transaction_date.to_string(),
                "description": transaction.description,
                "amount": row.amount.abs(),
                "category": category.map(|category| json!({
                    "name": category.name,
                    "color": category.color,
                    "icon": category.icon,
                })),
                "account": {
                    "name": account.map(|account| account.name.as_str()),
                    "bank": account.map_or(Value::Null, bank),
                },
                "labels": labels,
            })
        })
        .collect()
}

/// Income and expense bucketed by day (a span of up to [`DAILY_BUCKET_MAX_DAYS`]) or by month,
/// every bucket of the span present, with running totals.
fn over_time(rows: &[Row]) -> Value {
    let Some((first, last)) = first_and_last(rows) else {
        return json!({ "bucket": "day", "points": [] });
    };
    let daily = (last - first).get_days() <= DAILY_BUCKET_MAX_DAYS;
    let bucket_of = |date: Date| if daily { date } else { date.first_of_month() };

    let mut buckets: HashMap<Date, (i64, i64)> = HashMap::new();
    for row in rows {
        let bucket = buckets.entry(bucket_of(row.transaction.transaction_date)).or_default();
        if row.transaction.is_income_side() {
            bucket.0 += row.amount;
        } else if row.transaction.is_expense_side() {
            bucket.1 -= row.amount;
        }
    }

    let mut points = Vec::new();
    let (mut cumulative_expense, mut cumulative_net) = (0, 0);
    let mut cursor = bucket_of(first);
    while cursor <= bucket_of(last) {
        let (income, expense) = buckets.get(&cursor).copied().unwrap_or_default();
        cumulative_expense += expense;
        cumulative_net += income - expense;
        points.push(json!({
            "date": cursor.strftime(if daily { "%Y-%m-%d" } else { "%Y-%m" }).to_string(),
            "label": cursor.strftime(if daily { "%b %-d" } else { "%b %Y" }).to_string(),
            "income": income,
            "expense": expense,
            "cumulative_expense": cumulative_expense,
            "cumulative_net": cumulative_net,
        }));
        cursor = cursor.saturating_add(if daily { 1.day() } else { 1.month() });
    }

    json!({ "bucket": if daily { "day" } else { "month" }, "points": points })
}

fn first_and_last(rows: &[Row]) -> Option<(Date, Date)> {
    let dates = rows.iter().map(|row| row.transaction.transaction_date);
    Some((dates.clone().min()?, dates.max()?))
}

/// How many calendar days the rows span, both ends included.
fn span_in_days(rows: &[Row]) -> i64 {
    first_and_last(rows).map_or(0, |(first, last)| i64::from((last - first).get_days()) + 1)
}

/// PHP's `trim()`, which strips only ASCII whitespace and NUL.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}
