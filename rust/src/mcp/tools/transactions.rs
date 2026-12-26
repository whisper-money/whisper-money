//! The tools that search the user's transactions and add them up.

use laravel::db;
use laravel::prelude::OrAbort;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::http::handlers::api_v1::categories::TYPES;
use crate::http::handlers::api_v1::input::{Rule, Validator, int_value};
use crate::http::handlers::api_v1::transactions::{
    CarriedLabel, LabelColumns, carried_labels, date_rules, labels_of, rows_in_order, search, with_resource_relations,
};
use crate::http::handlers::api_v1::{Owned, enum_value, transaction_aggregates};
use crate::mcp::tool::{READ, Tool, ToolCall};
use crate::models::Transaction;
use crate::models::concerns::SoftDeletes;
use crate::rules::php_int_cast;
use crate::services::transaction_aggregator::{self, DIMENSIONS, METRICS};
use crate::space_resolver::owned_in_space;
use crate::support::money;

const DEFAULT_LIMIT: i64 = 50;

/// The metrics that are amounts, and so get a formatted twin.
const AMOUNT_METRICS: [&str; 4] = ["sum", "avg", "min", "max"];

// @parity mcp:tool:search_transactions
pub static SEARCH: Tool = Tool {
    name: "search_transactions",
    description: "Search and filter the user's transactions by text, category, account, label, date range and amount. Use it to analyse spending, or to find recurring charges by grouping results by merchant.",
    arguments: || {
        json!({
            "query": { "type": "string", "description": "Free text matched against description, creditor and debtor names." },
            "account_id": { "type": "string", "description": "Restrict to a single account id." },
            "category_id": { "type": "string", "description": "Restrict to a single category id." },
            "label_ids": { "type": "array", "items": { "type": "string" }, "description": "Restrict to transactions carrying any of these label ids. Call list_labels to see valid ids." },
            "from": { "type": "string", "description": "Earliest transaction date, YYYY-MM-DD." },
            "to": { "type": "string", "description": "Latest transaction date, YYYY-MM-DD." },
            "min_amount": { "type": "integer", "description": "Minimum signed amount in the account currency's minor units." },
            "max_amount": { "type": "integer", "description": "Maximum signed amount in the account currency's minor units." },
            "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Max rows to return (default 50)." },
            "space": { "type": "string", "description": "Space id to query. Defaults to the personal space." },
        })
    },
    respond: |call| Box::pin(search_transactions(call)),
    ..READ
};

async fn search_transactions(mut call: ToolCall) -> laravel::Result<Value> {
    Validator::new(&call.arguments)
        .field("from", &date_rules())
        .field("to", &date_rules())
        .field("limit", &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(200)])
        .finish()?;
    let space = call.space().await?;
    call.own_ids(&space, "label_ids", Owned::Labels).await?;
    call.refuse_lists(&["query", "account_id", "category_id"])?;

    // No rule checks an amount, so it is read as `intval` reads anything.
    for field in ["min_amount", "max_amount"] {
        if let Some(amount) = call.arguments.get(field).map(intval) {
            call.arguments.merge(field, json!(amount));
        }
    }
    let mut wanted = owned_in_space::<Transaction>(&call.user, &space) & Transaction::not_deleted();
    wanted &= search(&call.arguments);
    // The tool names neither list, but takes both, as every filter of `TransactionSearch`.
    for (field, column) in [
        ("account_ids", "transactions.account_id"),
        ("category_ids", "transactions.category_id"),
    ] {
        let ids = call.texts(field)?;
        if !ids.is_empty() {
            wanted &= db::col(column).is_in(ids);
        }
    }

    let limit = call.arguments.get("limit").map_or(DEFAULT_LIMIT, int_value);
    let transactions = with_resource_relations(Transaction::query())
        .filter(wanted)
        .order_by(Transaction::transaction_date.desc())
        .limit(limit.unsigned_abs())
        .get()
        .await?;
    let ids: Vec<Uuid> = transactions.iter().map(|transaction| transaction.id).collect();
    let labels = carried_labels(&ids, LabelColumns::Shown).await?;

    Ok(json!({
        "space_id": space.id,
        "count": transactions.len(),
        "transactions": transactions.iter().map(|transaction| transaction_row(transaction, &labels)).collect::<Vec<_>>(),
    }))
}

/// PHP's `intval` of any value.
fn intval(value: &Value) -> i64 {
    match value {
        Value::Array(items) => i64::from(!items.is_empty()),
        Value::Object(items) => i64::from(!items.is_empty()),
        Value::String(text) => php_int_cast(text),
        _ => int_value(value),
    }
}

/// `PresentsTransactions`: the row every transaction tool answers with, from a transaction with its
/// account and category loaded.
fn transaction_row(transaction: &Transaction, labels: &[CarriedLabel]) -> Value {
    let account = transaction
        .account
        .try_loaded()
        .filter(|account| account.deleted_at.is_none());
    let category = transaction.category.try_loaded().and_then(Option::as_ref);

    json!({
        "id": transaction.id,
        "date": transaction.transaction_date.to_string(),
        "description": transaction.description,
        "source_description": transaction.source_text(),
        "amount": transaction.amount,
        "currency": transaction.currency_code,
        "category_id": transaction.category_id,
        "category": category.map(|category| &category.name),
        "category_source": transaction.category_source.map(enum_value),
        "account_id": transaction.account_id,
        "account": account.map(|account| &account.name),
        "source": enum_value(transaction.source),
        "creditor_name": transaction.creditor_name,
        "debtor_name": transaction.debtor_name,
        "notes": transaction.notes,
        "split_parent_id": transaction.split_parent_id,
        "labels": labels_of(transaction, labels),
    })
}

/// [`transaction_row`] of each of these rows, as they now are, in this order.
pub(super) async fn shown_transactions(ids: &[Uuid]) -> laravel::Result<Vec<Value>> {
    let rows = with_resource_relations(Transaction::query().filter(Transaction::id.is_in(ids.to_vec())))
        .get()
        .await?;
    let labels = carried_labels(ids, LabelColumns::Shown).await?;

    Ok(rows_in_order(&rows, ids)
        .map(|row| transaction_row(row, &labels))
        .collect())
}

pub(super) async fn shown_transaction(id: Uuid) -> laravel::Result<Value> {
    shown_transactions(&[id]).await?.pop().or_abort(404)
}

// @parity mcp:tool:aggregate_transactions
pub static AGGREGATE: Tool = Tool {
    name: "aggregate_transactions",
    description: "Group and add up the user's transactions in a space by up to two of day, week, month, year, category, label, account and type: sum, count, avg, min and max per bucket and currency.",
    arguments: || {
        json!({
            "from": { "type": "string", "description": "Earliest transaction date, YYYY-MM-DD." },
            "to": { "type": "string", "description": "Latest transaction date, YYYY-MM-DD." },
            "group_by": { "type": "array", "items": { "type": "string", "enum": DIMENSIONS }, "description": "Up to two dimensions, at most one of them a period (day, week, month, year). A week is named by its Monday. Omit to add up per currency only. Grouped by a period, every period of the range is returned, with zeros where nothing was booked." },
            "metrics": { "type": "array", "items": { "type": "string", "enum": METRICS }, "description": "Defaults to sum and count. Amounts are signed (negative for money out) and avg/min/max are null on an empty bucket. Without a types filter, transfers, savings and investments are added in too." },
            "category_ids": { "type": "array", "items": { "type": "string" }, "description": "Only these categories. Call list_categories to see valid ids." },
            "include_subcategories": { "type": "boolean", "description": "Whether category_ids also match their subcategories (default true)." },
            "label_ids": { "type": "array", "items": { "type": "string" }, "description": "Only transactions with any of these labels; grouped by label, only these labels are listed. Call list_labels to see valid ids." },
            "account_ids": { "type": "array", "items": { "type": "string" }, "description": "Only these accounts. Call list_accounts to see valid ids." },
            "types": { "type": "array", "items": { "type": "string", "enum": TYPES }, "description": "Only these types. A transaction's type is its category's; an uncategorized one is expense when money went out, income otherwise." },
            "query": { "type": "string", "description": "Free text matched against description, creditor and debtor names." },
            "space": { "type": "string", "description": "Space id to query. Defaults to the personal space." },
        })
    },
    required: &["from", "to"],
    respond: |call| Box::pin(aggregate_transactions(call)),
    ..READ
};

async fn aggregate_transactions(mut call: ToolCall) -> laravel::Result<Value> {
    let mut input = call.arguments.clone();
    transaction_aggregates::normalize(&mut input);
    transaction_aggregates::validate(&input, None)?;

    let space = call.space().await?;
    // Looked up as sent, not as normalized: ids in one comma-separated text are no id.
    for (field, kind) in [
        ("label_ids", Owned::Labels),
        ("account_ids", Owned::Accounts),
        ("category_ids", Owned::Categories),
    ] {
        input.merge(field, json!(call.own_ids(&space, field, kind).await?));
    }

    let parameters = transaction_aggregates::parameters(&input);
    let mut aggregate = transaction_aggregator::aggregate(&call.user, &space, &parameters).await?;
    for bucket in aggregate["buckets"].as_array_mut().into_iter().flatten() {
        add_formatted_amounts(bucket);
    }

    let mut answer = json!({ "space_id": space.id });
    if let (Value::Object(answer), Value::Object(aggregate)) = (&mut answer, aggregate) {
        answer.extend(aggregate);
    }

    Ok(answer)
}

/// Each amount again as text, in the bucket's own currency: it saves the assistant scaling minor
/// units itself.
fn add_formatted_amounts(bucket: &mut Value) {
    let currency = bucket["currency"].as_str().unwrap_or_default().to_owned();
    for metric in AMOUNT_METRICS {
        if let Some(amount) = bucket.get(metric).and_then(Value::as_i64) {
            bucket[format!("{metric}_formatted")] = json!(money::format(amount, &currency));
        }
    }
}
