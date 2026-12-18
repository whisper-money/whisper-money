use laravel::http::{Next, middleware};
use laravel::prelude::*;
use laravel::routing::RouteModel;

use crate::models::concerns::SoftDeletes;
use crate::models::{
    Account, AutomationRule, BankingConnection, Budget, Category, Label, PersonalAccessToken, SavingsGoal, Transaction,
};

/// A deleted account named by the route is a `404` before anything validates the request, as
/// PHP's route model binding leaves soft-deleted rows out. The framework's binding finds them.
#[middleware]
pub async fn hide_deleted_accounts(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<Account>(&request, "account").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a bank connection.
#[middleware]
pub async fn hide_deleted_banking_connections(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<BankingConnection>(&request, "connection").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a category.
#[middleware]
pub async fn hide_deleted_categories(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<Category>(&request, "category").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a label.
#[middleware]
pub async fn hide_deleted_labels(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<Label>(&request, "label").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for an automation rule.
#[middleware]
pub async fn hide_deleted_automation_rules(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<AutomationRule>(&request, "automation_rule").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a transaction.
#[middleware]
pub async fn hide_deleted_transactions(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<Transaction>(&request, "transaction").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a budget.
#[middleware]
pub async fn hide_deleted_budgets(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<Budget>(&request, "budget").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a savings goal.
#[middleware]
pub async fn hide_deleted_savings_goals(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<SavingsGoal>(&request, "savings_goal").await?;

    Ok(next.run(request).await)
}

async fn abort_if_deleted<M: SoftDeletes + RouteModel>(request: &Request, parameter: &str) -> laravel::Result<()> {
    let model: M = request.model(parameter).await?;
    if model.is_deleted() {
        laravel::abort!(404);
    }

    Ok(())
}

/// Resolves the route's personal access token before `block-demo`/`block-shared` run, as PHP's
/// route model binding does: a token that doesn't exist is a `404` even for a shared account.
#[middleware]
pub async fn bind_personal_access_token(request: Request, next: Next) -> laravel::Result<Response> {
    let _: PersonalAccessToken = request.model("personal_access_token").await?;

    Ok(next.run(request).await)
}
