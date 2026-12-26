//! The dashboard's spending figures over a range: the expense total and the top categories.

use laravel::prelude::*;
use serde_json::{Value, json};

use super::{drill_parent, validated_period};
use crate::http::handlers::api_v1::input::{ApiInput, Rule, uuid};
use crate::models::User;
use crate::services::category_spending;

/// What was spent on expense categories in the range and in the period before
/// (`monthlySpending`): `{current, previous}`, never below 0.
// @parity route:GET /api/dashboard/monthly-spending
pub async fn monthly(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let period = validated_period(&ApiInput::query(&request), |_| {})?;

    Ok(Json(json!({
        "current": category_spending::expense_total(&user, period).await?,
        "previous": category_spending::expense_total(&user, period.previous()).await?,
    })))
}

/// The range's ten top spending categories up the tree, each against the period before
/// (`topCategories`): with `parent`, that category's children and what sits on it directly.
// @parity route:GET /api/dashboard/top-categories
pub async fn categories(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Json<Vec<Value>>> {
    let input = ApiInput::query(&request);
    let period = validated_period(&input, |validator| {
        validator.field("parent", &[Rule::Nullable, Rule::Check(&uuid)]);
    })?;

    let spending = category_spending::compared_expense(&user, period, drill_parent(&input)).await?;

    Ok(Json(spending.categories))
}
