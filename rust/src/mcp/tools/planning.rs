//! The tools that list what the user plans: budgets and savings goals.

use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use crate::http::handlers::api_v1::budgets::{Tracked, TrackedRow, current_periods, tracked, tracked_by};
use crate::http::handlers::api_v1::enum_value;
use crate::http::handlers::api_v1::savings_goals::figures;
use crate::mcp::tool::{READ, Tool, ToolCall};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Budget, SavingsGoal, User};
use crate::space_resolver::owned_in_space;

// @parity mcp:tool:list_budgets
pub static BUDGETS: Tool = Tool {
    name: "list_budgets",
    description: "List the user's budgets with the current period's allocated, spent and remaining amounts, plus the categories and labels each one tracks. Covers the whole account.",
    respond: |call| Box::pin(budgets(call)),
    ..READ
};

async fn budgets(call: ToolCall) -> laravel::Result<Value> {
    let budgets = Budget::query()
        .filter(Budget::user_id.eq(call.user.id) & Budget::not_archived() & Budget::not_deleted())
        .order_by(Budget::name)
        .get()
        .await?;
    let ids: Vec<Uuid> = budgets.iter().map(|budget| budget.id).collect();
    let categories = tracked(&ids, Tracked::Categories).await?;
    let labels = tracked(&ids, Tracked::Labels).await?;
    let periods = current_periods(&call.user, &ids).await?;

    Ok(json!({
        "currency": call.user.currency_code,
        "budgets": budgets
            .iter()
            .map(|budget| budget_row(budget, &categories, &labels, periods.get(&budget.id)))
            .collect::<Vec<_>>(),
    }))
}

/// `PresentsBudgets`: the row every budget tool answers with, of one budget as it now is.
pub(super) async fn shown_budget(user: &User, id: Uuid) -> laravel::Result<Value> {
    let budget = Budget::find_or_fail(id).await?;
    let categories = tracked(&[id], Tracked::Categories).await?;
    let labels = tracked(&[id], Tracked::Labels).await?;
    let periods = current_periods(user, &[id]).await?;

    Ok(budget_row(&budget, &categories, &labels, periods.get(&id)))
}

fn budget_row(budget: &Budget, categories: &[TrackedRow], labels: &[TrackedRow], period: Option<&Value>) -> Value {
    json!({
        "id": budget.id,
        "name": budget.name,
        "period_type": enum_value(budget.period_type),
        "period_start_day": budget.period_start_day,
        "rollover_type": enum_value(budget.rollover_type),
        "is_catch_all": budget.is_catch_all,
        "categories": tracked_by(budget, categories),
        "labels": tracked_by(budget, labels),
        "current_period": period,
    })
}

// @parity mcp:tool:list_savings_goals
pub static SAVINGS_GOALS: Tool = Tool {
    name: "list_savings_goals",
    description: "List the savings goals of a space, archived ones included: one-off goals with their progress towards the total, monthly goals with the month in progress and every past month against its target.",
    arguments: || json!({ "space": { "type": "string", "description": "Space id. Defaults to the personal space." } }),
    respond: |call| Box::pin(savings_goals(call)),
    ..READ
};

/// `SavingsGoalPresenter::all`: one-off goals first, as the pages list them, then monthly ones,
/// oldest first.
async fn savings_goals(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let mut goals = SavingsGoal::query()
        .filter(owned_in_space::<SavingsGoal>(&call.user, &space) & SavingsGoal::not_deleted())
        .with(SavingsGoal::user)
        .order_by(SavingsGoal::position)
        .order_by(SavingsGoal::name)
        .get()
        .await?;
    goals.sort_by_key(|goal| (goal.is_monthly(), goal.created_at.filter(|_| goal.is_monthly())));
    let mut figures = figures(&goals).await?;

    Ok(json!({
        "currency": call.user.currency_code,
        "savings_goals": goals
            .iter()
            .map(|goal| savings_goal_row(goal, figures.remove(&goal.id)))
            .collect::<Vec<_>>(),
    }))
}

/// `SavingsGoalPresenter::one`: one goal as it now is.
pub(super) async fn shown_savings_goal(id: Uuid) -> laravel::Result<Value> {
    let mut goals = vec![SavingsGoal::find_or_fail(id).await?];
    goals.load(SavingsGoal::user).await?;
    let figures = figures(&goals).await?.remove(&id);

    Ok(savings_goal_row(&goals[0], figures))
}

/// `SavingsGoalPresenter::row`: the row every savings goal tool answers with.
fn savings_goal_row(goal: &SavingsGoal, figures: Option<Value>) -> Value {
    let mut row = Map::from_iter([
        ("id".to_owned(), json!(goal.id)),
        ("name".to_owned(), json!(goal.name)),
        ("kind".to_owned(), json!(enum_value(goal.kind))),
        ("label_id".to_owned(), json!(goal.label_id)),
        ("archived".to_owned(), json!(goal.archived_at.is_some())),
    ]);
    if let Some(Value::Object(figures)) = figures {
        row.extend(figures);
    }

    Value::Object(row)
}
