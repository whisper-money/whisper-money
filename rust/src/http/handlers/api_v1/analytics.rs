//! `AnalyticsController`: read-only figures over the user's whole account, with the range requests
//! (`AnalyticsRangeRequest` and its children) and the resources they answer with.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::input::{ApiInput, Rule, Validator, date, date_format, formatted_day, uuid_value};
use super::savings_goals::current_month;
use crate::enums::SavingsGoalMonthStatus;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, User};
use crate::rules::strict_day;
use crate::services::cashflow_analytics::{self, MAX_TREND_MONTHS};
use crate::services::category_spending::{self, Node};
use crate::services::credit_cards::CreditCardStatements;
use crate::services::label_spending;
use crate::services::net_worth;
use crate::services::period::Period;
use crate::services::savings_goals::monthly;
use crate::support::dates::year_month;

/// `AnalyticsRangeRequest::DEFAULT_MAX_MONTHS`: every month a range touches is walked through.
const DEFAULT_MAX_MONTHS: i32 = 120;

/// The period's income and expenses next to the period before, where the money came from and went,
/// and the monthly trend. The range can touch at most 24 months, one trend row each.
// @parity route:GET /api/v1/analytics/cashflow
// @parity form-request:App\Http\Requests\Api\V1\CashflowRequest
pub async fn cashflow(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = ApiInput::query(&request);
    let mut validator = range_rules(&input);
    let period = validated_period(&mut validator, &input, MAX_TREND_MONTHS)?;

    let summary = cashflow_analytics::summary(&user, period).await?;
    let sankey = cashflow_analytics::sankey(&user, period, None, None).await?;
    let (from, to) = (period.from.date(), period.to.date());
    let trend = cashflow_analytics::trend(&user, from.first_of_month(), to.last_of_month(), None).await?;

    Ok(Json(json!({
        "data": {
            "currency": user.currency_code,
            "summary": {
                "current": cashflow_period(&summary["current"]),
                "previous": cashflow_period(&summary["previous"]),
            },
            "sankey": {
                "income_categories": category_amounts(&sankey["income_categories"]),
                "expense_categories": category_amounts(&sankey["expense_categories"]),
                "total_income": sankey["total_income"],
                "total_expense": sankey["total_expense"],
            },
            "trend": trend,
        },
    })))
}

/// Net worth at the end of the range and of the period before, with every account's balance at
/// the end of each month (each day, for `granularity=daily`, up to 366 days).
// @parity route:GET /api/v1/analytics/net-worth
// @parity form-request:App\Http\Requests\Api\V1\NetWorthRequest
// @parity api-resource:App\Http\Resources\V1\NetWorthResource
// @parity api-resource:App\Http\Resources\V1\NetWorthPointResource
pub async fn net_worth(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    const MAX_DAILY_DAYS: i64 = 366;

    let input = ApiInput::query(&request);
    let daily = input.get("granularity").and_then(Value::as_str) == Some("daily");
    let mut validator = range_rules(&input);
    validator.field("granularity", &[Rule::Sometimes, Rule::OneOf(&["monthly", "daily"])]);
    // Added before `validated_period`, it keeps the month cap from answering too (`rangeRefusal`).
    let span = range_of(&input).map(|(from, to)| i64::from((to - from).get_days()) + 1);
    if daily && validator.passes() && span.is_some_and(|days| days > MAX_DAILY_DAYS) {
        validator.add(
            "to",
            format!(
                "A daily net worth can cover at most {MAX_DAILY_DAYS} days. Ask for monthly granularity for a longer range."
            ),
        );
    }
    let period = validated_period(&mut validator, &input, DEFAULT_MAX_MONTHS)?;

    let report = net_worth::report(&user, period, daily).await?;
    let accounts = report["evolution"]["accounts"]
        .as_array()
        .cloned()
        .or_else(|| {
            report["evolution"]["accounts"]
                .as_object()
                .map(|accounts| accounts.values().cloned().collect())
        })
        .unwrap_or_default();
    let ids: Vec<String> = accounts
        .iter()
        .filter_map(|account| account["id"].as_str().map(str::to_owned))
        .collect();
    let counted = report["counted_account_ids"].as_array().cloned().unwrap_or_default();

    Ok(Json(json!({
        "data": {
            "currency": user.currency_code,
            "granularity": report["granularity"],
            "net_worth": report["current"]["current"],
            "previous_net_worth": report["current"]["previous"],
            "accounts": accounts.iter().map(|account| json!({
                "id": account["id"],
                "name": account["name"],
                "type": account["type"],
                "currency": account["currency_code"],
                "counts_in_net_worth": counted.contains(&account["id"]),
            })).collect::<Vec<_>>(),
            "evolution": report["evolution"]["data"]
                .as_array()
                .map(|points| points.iter().map(|point| net_worth_point(point, &ids)).collect::<Vec<_>>())
                .unwrap_or_default(),
        },
    })))
}

/// `NetWorthPointResource`: one period with every account's balance in it.
fn net_worth_point(point: &Value, ids: &[String]) -> Value {
    let period = if point.get("month").is_some_and(|month| !month.is_null()) {
        &point["month"]
    } else {
        &point["date"]
    };

    json!({
        "period": period,
        "balances": ids.iter().map(|id| {
            let original = &point[format!("{id}_original")];
            json!({
                "account_id": id,
                "balance": point[id],
                "original_balance": original["amount"],
                "original_currency": original["currency_code"],
                "invested_amount": point[format!("{id}_invested")],
            })
        }).collect::<Vec<_>>(),
    })
}

/// Expense spending by category over the range, biggest first, refunds left to the cashflow.
// @parity route:GET /api/v1/analytics/spending-by-category
// @parity form-request:App\Http\Requests\Api\V1\SpendingByCategoryRequest
// @parity api-resource:App\Http\Resources\V1\SpendingByCategoryResource
pub async fn spending_by_category(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::query(&request);
    let parents = own_categories(&user, input.get("parent_category_id")).await?;
    let is_own = |value: &Value| {
        let found = uuid_value(value).is_some_and(|id| parents.contains(&id));
        (!found).then(|| "The parent_category_id is not one of your categories.".to_owned())
    };
    let mut validator = range_rules(&input);
    validator.field(
        "parent_category_id",
        &[Rule::Nullable, Rule::Check(&uuid), Rule::Exists(&is_own)],
    );
    let period = validated_period(&mut validator, &input, DEFAULT_MAX_MONTHS)?;
    let parent = input.get("parent_category_id").and_then(uuid_value);

    let mut categories = category_spending::for_period(user.id, period, parent).await?;
    categories.sort_by_key(|node| std::cmp::Reverse(node.amount));

    Ok(Json(json!({
        "data": {
            "currency": user.currency_code,
            "total": categories.iter().map(|node| node.amount).sum::<i64>(),
            "categories": categories.iter().map(node_amount).collect::<Vec<_>>(),
        },
    })))
}

/// Spending by label over the range, biggest first, each against the period before.
// @parity route:GET /api/v1/analytics/spending-by-label
// @parity form-request:App\Http\Requests\Api\V1\AnalyticsRangeRequest
// @parity api-resource:App\Http\Resources\V1\SpendingByLabelResource
// @parity api-resource:App\Http\Resources\V1\LabelAmountResource
pub async fn spending_by_label(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::query(&request);
    let mut validator = range_rules(&input);
    let period = validated_period(&mut validator, &input, DEFAULT_MAX_MONTHS)?;

    let labels = label_spending::compared_for_period(user.id, period, None).await?;
    let previous = period.previous();

    Ok(Json(json!({
        "data": {
            "currency": user.currency_code,
            "total": labels.first().map_or(json!(0), |label| label["total_amount"].clone()),
            "previous_from": previous.from.date().to_string(),
            "previous_to": previous.to.date().to_string(),
            "labels": labels.iter().map(|label| json!({
                "label_id": label["id"],
                "name": label["name"],
                "color": label["color"],
                "amount": label["amount"],
                "previous_amount": label["previous_amount"],
            })).collect::<Vec<_>>(),
        },
    })))
}

/// What every live credit card has used of its limit in the statement period running today.
// @parity route:GET /api/v1/analytics/credit-card-usage
// @parity api-resource:App\Http\Resources\V1\CreditCardUsageResource
pub async fn credit_card_usage(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let cards = CreditCardStatements::default().live_usage_for(&user).await?;

    Ok(Json(json!({
        "data": cards.iter().map(|(account, usage)| json!({
            "account_id": account.id,
            "name": account.name,
            "currency": account.currency_code,
            "limit": usage.limit,
            "used": usage.used,
            "available": usage.available,
            "period_from": usage.period_from.to_string(),
            "period_to": usage.period_to.to_string(),
            "daily": usage.daily,
        })).collect::<Vec<_>>(),
    })))
}

/// This month's saving across the running monthly goals, and how last month went
/// (`CurrentMonthSavings::forUser`).
// @parity route:GET /api/v1/analytics/monthly-savings
// @parity api-resource:App\Http\Resources\V1\MonthlySavingsResource
pub async fn monthly_savings(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let today = user.local_today();
    let goals = monthly::running_goals(&user).await?;
    let added_up: Vec<&Value> = goals
        .iter()
        .map(|goal| &goal["monthly"]["current"])
        .filter(|month| !month.is_null() && !is_unjudged(&month["status"]))
        .collect();
    let sum = |field: &str| {
        added_up
            .iter()
            .map(|month| month[field].as_i64().unwrap_or(0))
            .sum::<i64>()
    };

    Ok(Json(json!({
        "data": {
            "currency": user.currency_code,
            "month": year_month(today),
            "saved": sum("saved"),
            "target": sum("target"),
            "days_left": i32::from(today.days_in_month()) - i32::from(today.day()) + 1,
            "goals": goals.iter().map(|goal| json!({
                "id": goal["id"],
                "name": goal["name"],
                "current": current_month(&goal["monthly"]["current"]),
            })).collect::<Vec<_>>(),
            "last_month": monthly::last_month(&user).await?,
        },
    })))
}

/// A partial or archived month is shown, never added up.
fn is_unjudged(status: &Value) -> bool {
    matches!(
        SavingsGoalMonthStatus::deserialize(status),
        Ok(SavingsGoalMonthStatus::Partial | SavingsGoalMonthStatus::Archived)
    )
}

/// `AnalyticsRangeRequest::rules`: a `from` and a `to`, written `Y-m-d`, in order.
fn range_rules<'a>(input: &'a ApiInput) -> Validator<'a> {
    let mut validator = Validator::new(input);
    validator
        .field("from", &[Rule::Required, Rule::Check(&date), Rule::Check(&date_format)])
        .field(
            "to",
            &[
                Rule::Required,
                Rule::Check(&date),
                Rule::Check(&date_format),
                Rule::Check(&|value| on_or_after_from(value, input.get("from"))),
            ],
        );

    validator
}

/// `after_or_equal:from` on a field with `date_format:Y-m-d`: the `from` sent, read the same way.
/// With no `from` there is nothing to be after.
fn on_or_after_from(to: &Value, from: Option<&Value>) -> Option<String> {
    let fits = match from.filter(|from| !from.is_null()) {
        None => to.is_string() || to.is_number(),
        Some(from) => {
            (to.is_string() || to.is_number())
                && formatted_day(to)
                    .zip(formatted_day(from))
                    .is_some_and(|(to, from)| to >= from)
        }
    };

    (!fits).then(|| "The :attribute field must be a date after or equal to from.".to_owned())
}

/// The rules' verdict, then the `after` hook's refusal of a range touching more than `max_months`
/// calendar months, under `to`; the period on success.
fn validated_period(validator: &mut Validator<'_>, input: &ApiInput, max_months: i32) -> laravel::Result<Period> {
    if validator.passes()
        && let Some((from, to)) = range_of(input)
        && months_touched(from, to) > max_months
    {
        validator.add(
            "to",
            format!("The range can touch at most {max_months} calendar months."),
        );
    }
    validator.finish()?;

    // The rules passed, so both days read.
    let Some((from, to)) = range_of(input) else {
        laravel::abort!(422);
    };

    Ok(Period::new(from, to))
}

/// The `from` and `to` days, once they are valid.
fn range_of(input: &ApiInput) -> Option<(Date, Date)> {
    let day = |field: &str| input.text(field).and_then(strict_day);

    day("from").zip(day("to"))
}

/// `PeriodComparator::monthsTouched`.
fn months_touched(from: Date, to: Date) -> i32 {
    (i32::from(to.year()) - i32::from(from.year())) * 12 + i32::from(to.month()) - i32::from(from.month()) + 1
}

/// Laravel's `uuid`, for a [`Rule::Check`].
fn uuid(value: &Value) -> Option<String> {
    uuid_value(value)
        .is_none()
        .then(|| "The :attribute field must be a valid UUID.".to_owned())
}

/// The caller's live categories among the id sent (`exists:categories` scoped to them).
async fn own_categories(user: &User, sent: Option<&Value>) -> laravel::Result<Vec<Uuid>> {
    let Some(id) = sent.and_then(uuid_value) else {
        return Ok(Vec::new());
    };

    Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted() & Category::id.eq(id))
        .pluck(Category::id)
        .await
}

/// `CashflowPeriodResource`: `reserved` and `budgets` only where the summary has them.
// @parity api-resource:App\Http\Resources\V1\CashflowPeriodResource
// @parity api-resource:App\Http\Resources\V1\CashflowResource
fn cashflow_period(summary: &Value) -> Value {
    let mut shown = json!({
        "income": summary["income"],
        "expense": summary["expense"],
        "net": summary["net"],
        "savings_rate": summary["savings_rate"],
        "savings": summary["savings"],
        "investments": summary["investments"],
        "fixed_expense": summary["fixed_expense"],
        "variable_expense": summary["variable_expense"],
        "general_expense": summary["general_expense"],
    });
    if let Some(reserved) = summary.get("reserved") {
        shown["reserved"] = reserved.clone();
    }
    if let Some(budgets) = summary.get("budgets").and_then(Value::as_array) {
        shown["budgets"] = budgets.iter().map(cashflow_budget).collect();
    }

    shown
}

/// `CashflowBudgetResource`.
// @parity api-resource:App\Http\Resources\V1\CashflowBudgetResource
fn cashflow_budget(budget: &Value) -> Value {
    json!({
        "budget_id": budget["budget_id"],
        "budget_period_id": budget["budget_period_id"],
        "name": budget["name"],
        "start_date": budget["start_date"],
        "end_date": budget["end_date"],
        "expense_type": budget["expense_type"],
        "allocated": budget["allocated"],
        "spent": budget["spent"],
        "margin": budget["margin"],
    })
}

fn category_amounts(rows: &Value) -> Vec<Value> {
    rows.as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    category_amount(
                        &row["category_id"],
                        &row["category"],
                        &row["amount"],
                        &row["has_children"],
                        &row["is_direct"],
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn node_amount(node: &Node) -> Value {
    category_amount(
        &json!(node.category_id),
        &node.category,
        &json!(node.amount),
        &json!(node.has_children),
        &json!(node.is_direct),
    )
}

/// `CategoryAmountResource`: a rolled-up row with its category drawn flat.
// @parity api-resource:App\Http\Resources\V1\CategoryAmountResource
fn category_amount(id: &Value, category: &Value, amount: &Value, has_children: &Value, is_direct: &Value) -> Value {
    json!({
        "category_id": id,
        "name": category["name"],
        "type": category["type"],
        "color": category["color"],
        "icon": category["icon"],
        "amount": amount,
        "has_children": has_children,
        "is_direct": is_direct,
    })
}
