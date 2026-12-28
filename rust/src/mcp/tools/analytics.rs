//! The figures over the user's whole account, from the services the web screens and the public API
//! read too.

use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use crate::http::handlers::api_v1::analytics::{
    DEFAULT_MAX_MONTHS, current_month_savings, range_rules, validated_period,
};
use crate::http::handlers::api_v1::input::{Rule, Validator, carbon_moment, date, cast_to_string};
use crate::mcp::tool::{READ, Tool, ToolCall};
use crate::services::credit_cards::CreditCardStatements;
use crate::services::period::Period;
use crate::services::{cashflow_analytics, category_spending, label_spending, net_worth};
use crate::support::money;
use crate::support::date_parsing::Moment;

/// `PeriodComparator::rules` and `fromRequest`, with the tool's own `rules`: any text `strtotime`
/// reads as a day will do, and it keeps the time of day in it.
fn period_of(
    call: &ToolCall,
    rules: impl FnOnce(&mut Validator<'_>),
    moment: fn(&Value) -> Option<Moment>,
) -> laravel::Result<Period> {
    let mut validator = Validator::new(&call.arguments);
    for bound in ["from", "to"] {
        validator.field(bound, &[Rule::Required, Rule::Check(&date)]);
    }
    rules(&mut validator);
    validator.finish()?;

    let bound = |field: &str| call.arguments.get(field).and_then(moment);

    bound("from")
        .zip(bound("to"))
        .and_then(|(from, to)| Period::between(&from, &to))
        .ok_or_else(|| laravel::Error::msg("The `from` or `to` day is out of range."))
}

/// The user's currency, then the figures in it.
fn with_currency(call: &ToolCall, figures: Value) -> Value {
    let mut answer = Map::from_iter([("currency".to_owned(), json!(call.user.currency_code))]);
    if let Value::Object(figures) = figures {
        answer.extend(figures);
    }

    Value::Object(answer)
}

// @parity mcp:tool:spending_by_category
pub static SPENDING_BY_CATEGORY: Tool = Tool {
    name: "spending_by_category",
    description: "Expense spending rolled up by category for a date range, across the user's whole account. Without parent_category_id it returns root categories; pass one to drill into its children.",
    arguments: || {
        json!({
            "from": { "type": "string", "description": "Start date, YYYY-MM-DD." },
            "to": { "type": "string", "description": "End date, YYYY-MM-DD." },
            "parent_category_id": { "type": "string", "description": "Drill into a parent category's children." },
        })
    },
    required: &["from", "to"],
    respond: |call| Box::pin(spending_by_category(call)),
    ..READ
};

async fn spending_by_category(call: ToolCall) -> laravel::Result<Value> {
    // Read as text, so the number 20270101 is that day and not a timestamp.
    let period = period_of(&call, |_| {}, |bound| carbon_moment(&cast_to_string(bound).into()))?;
    call.refuse_lists(&["parent_category_id"])?;
    let parent = call
        .arguments
        .get("parent_category_id")
        .map(cast_to_string)
        .filter(|id| !matches!(id.as_str(), "" | "0"))
        // No category has what is no id, so nothing is under it.
        .map(|id| {
            id.parse::<Uuid>()
                .ok()
                .filter(|parsed| parsed.to_string() == id)
                .unwrap_or_default()
        });

    let categories: Vec<Value> = category_spending::for_period(&call.user, period, parent)
        .await?
        .iter()
        .map(|node| {
            json!({
                "category_id": node.category_id,
                "category": node.category,
                "amount": node.amount,
                "has_children": node.has_children,
                "is_direct": node.is_direct,
                "amount_formatted": money::format(node.amount, &call.user.currency_code),
            })
        })
        .collect();

    Ok(with_currency(&call, json!({ "categories": categories })))
}

// @parity mcp:tool:spending_by_label
pub static SPENDING_BY_LABEL: Tool = Tool {
    name: "spending_by_label",
    description: "Expense spending by label for a date range, largest first, each against the previous period. Whole account; savings goal labels are left out.",
    arguments: || {
        json!({
            "from": { "type": "string", "description": "Start date, YYYY-MM-DD." },
            "to": { "type": "string", "description": format!("End date, YYYY-MM-DD, not before from. The range can touch at most {DEFAULT_MAX_MONTHS} calendar months.") },
        })
    },
    required: &["from", "to"],
    respond: |call| Box::pin(spending_by_label(call)),
    ..READ
};

async fn spending_by_label(call: ToolCall) -> laravel::Result<Value> {
    let mut validator = range_rules(&call.arguments);
    let period = validated_period(&mut validator, &call.arguments, DEFAULT_MAX_MONTHS)?;

    let previous = period.previous();
    let currency = &call.user.currency_code;
    let spent = label_spending::compared_for_period(&call.user, period, None).await?;
    let amount = |value: &Value| value.as_i64().unwrap_or_default();
    let total = spent.first().map_or(0, |label| amount(&label["total_amount"]));
    let labels: Vec<Value> = spent
        .iter()
        .map(|label| {
            json!({
                "label_id": label["id"],
                "name": label["name"],
                "color": label["color"],
                "amount": label["amount"],
                "amount_formatted": money::format(amount(&label["amount"]), currency),
                "previous_amount": label["previous_amount"],
            })
        })
        .collect();

    Ok(with_currency(
        &call,
        json!({
            "total": total,
            "total_formatted": money::format(total, currency),
            "previous_from": previous.from.date().to_string(),
            "previous_to": previous.to.date().to_string(),
            "labels": labels,
        }),
    ))
}

// @parity mcp:tool:get_cashflow
pub static CASHFLOW: Tool = Tool {
    name: "get_cashflow",
    description: "Full cashflow for a date range: income/expense/savings/investment summary (current vs previous, both with expense split fixed/variable/general), category sankey and monthly trend. Whole account.",
    arguments: || {
        json!({
            "from": { "type": "string", "description": "Start date, YYYY-MM-DD." },
            "to": { "type": "string", "description": "End date, YYYY-MM-DD. The summary's reserved and budgets count weekly, bi-weekly and monthly budgets for a range of up to 31 days, those plus quarterly ones for up to 92 days, and only yearly budgets for a longer one." },
        })
    },
    required: &["from", "to"],
    respond: |call| Box::pin(cashflow(call)),
    ..READ
};

async fn cashflow(call: ToolCall) -> laravel::Result<Value> {
    let period = period_of(&call, |_| {}, carbon_moment)?;
    let figures = cashflow_analytics::for_range(&call.user, period).await?;

    Ok(with_currency(&call, figures))
}

// @parity mcp:tool:get_net_worth
pub static NET_WORTH: Tool = Tool {
    name: "get_net_worth",
    description: "Net worth for a date range: the current total vs the previous period, plus each account's balance evolution. Set granularity to \"monthly\" (default) or \"daily\". Covers the whole account.",
    arguments: || {
        json!({
            "from": { "type": "string", "description": "Start date, YYYY-MM-DD." },
            "to": { "type": "string", "description": "End date, YYYY-MM-DD." },
            "granularity": { "type": "string", "enum": ["monthly", "daily"], "description": "Evolution granularity (default monthly). An account's balance in the evolution is null for a period it has no figure for: before its first balance or movement, or once it is archived." },
        })
    },
    required: &["from", "to"],
    respond: |call| Box::pin(net_worth_over_time(call)),
    ..READ
};

async fn net_worth_over_time(call: ToolCall) -> laravel::Result<Value> {
    let period = period_of(
        &call,
        |validator| {
            validator.field("granularity", &[Rule::Sometimes, Rule::OneOf(&["monthly", "daily"])]);
        },
        carbon_moment,
    )?;
    let daily = call.arguments.text("granularity") == Some("daily");
    let figures = net_worth::for_range(&call.user, period, daily, true).await?;

    Ok(with_currency(&call, figures))
}

// @parity mcp:tool:get_credit_card_usage
pub static CREDIT_CARD_USAGE: Tool = Tool {
    name: "get_credit_card_usage",
    description: "How much of each live credit card is in use: still to be charged, what is left of the limit, and day by day since the window opened. Whole account.",
    respond: |call| Box::pin(credit_card_usage(call)),
    ..READ
};

async fn credit_card_usage(call: ToolCall) -> laravel::Result<Value> {
    let cards = CreditCardStatements::default().live_usage_for(&call.user).await?;
    let cards: Vec<Value> = cards
        .iter()
        .map(|(card, usage)| {
            json!({
                "account_id": card.id,
                "name": card.name,
                "currency": card.currency_code,
                "limit": usage.limit,
                "used": usage.used,
                "available": usage.available,
                "period_from": usage.period_from,
                "period_to": usage.period_to,
                "daily": usage.daily,
                "used_formatted": money::format(usage.used, &card.currency_code),
            })
        })
        .collect();

    Ok(json!({ "credit_cards": cards }))
}

// @parity mcp:tool:get_monthly_savings
pub static MONTHLY_SAVINGS: Tool = Tool {
    name: "get_monthly_savings",
    description: "This month across the running monthly savings goals: saved against target, each goal's month and how many goals met their target last month. Whole account.",
    respond: |call| Box::pin(monthly_savings(call)),
    ..READ
};

async fn monthly_savings(call: ToolCall) -> laravel::Result<Value> {
    let mut savings = current_month_savings(&call.user).await?;
    for field in ["saved", "target"] {
        let amount = savings[field].as_i64().unwrap_or_default();
        savings.insert(
            format!("{field}_formatted"),
            json!(money::format(amount, &call.user.currency_code)),
        );
    }

    Ok(with_currency(&call, Value::Object(savings)))
}
