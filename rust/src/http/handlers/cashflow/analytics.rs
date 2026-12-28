//! `App\Http\Controllers\Api\CashflowAnalyticsController`: the cashflow page's figures, never
//! cached (`Cache-Control: no-store, private`).

use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::non_blank;
use crate::enums::CategoryType;
use crate::http::handlers::api_v1::input::{
    ApiInput, Rule, Validator, carbon_moment, date, int_value, uuid, uuid_value,
};
use crate::http::handlers::dashboard::{drill_parent, validated_period};
use crate::http::handlers::private;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, User};
use crate::rules::{RawInput, boolean_input, strict_day};
use crate::services::cashflow_analytics::{self, MAX_TREND_MONTHS};
use crate::services::period::Period;
use crate::services::savings_goals::monthly;

#[laravel::query]
pub struct MonthQuery {
    month: Option<String>,
}

// @parity route:GET /api/cashflow/summary
pub async fn summary(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let period = validated_period(&ApiInput::query(&request), |_| {})?;

    cashflow_json(cashflow_analytics::summary(&user, period).await?)
}

// @parity route:GET /api/cashflow/sankey
pub async fn sankey(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = ApiInput::query(&request);
    let period = validated_period(&input, |validator| {
        validator
            .field("parent", &[Rule::Nullable, Rule::Check(&uuid)])
            .field("category_id", &[Rule::Nullable, Rule::Check(&uuid)]);
    })?;
    let isolated = input.get("category_id").and_then(uuid_value);

    cashflow_json(cashflow_analytics::sankey(&user, period, drill_parent(&input), isolated).await?)
}

// @parity route:GET /api/cashflow/trend
pub async fn trend(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = ApiInput::query(&request);
    let mut validator = Validator::new(&input);
    validator
        .field(
            "months",
            &[
                Rule::Nullable,
                Rule::Integer,
                Rule::Min(1),
                Rule::Max(i64::from(MAX_TREND_MONTHS)),
            ],
        )
        .field("from", &[Rule::Nullable, Rule::Check(&date)])
        .field("to", &[Rule::Nullable, Rule::Check(&date)])
        .field("category_id", &[Rule::Nullable, Rule::Check(&uuid)])
        .finish()?;

    let bound = |field: &str| input.get(field).and_then(carbon_moment);
    let period = match (bound("from"), bound("to")) {
        (Some(from), Some(to)) => Period::between(&from, &to),
        (_, to) => {
            let end = to.map_or_else(|| Some(laravel::now().date()), |to| to.date());
            let months = input
                .get("months")
                .filter(|months| !months.is_null())
                .map_or(12, int_value);
            end.map(|end| Period::new(end.first_of_month().saturating_sub((months - 1).months()), end))
        }
    };
    let isolated = input.get("category_id").and_then(uuid_value);
    let data = cashflow_analytics::trend(&user, period.or_abort(422)?, isolated).await?;

    cashflow_json(json!({ "data": data }))
}

// @parity route:GET /api/cashflow/breakdown
pub async fn breakdown(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = ApiInput::query(&request);
    let period = validated_period(&input, |validator| {
        validator
            .field("type", &[Rule::Required, Rule::OneOf(&["income", "expense"])])
            .field("parent", &[Rule::Nullable, Rule::Check(&uuid)])
            .field("compare", &[Rule::Nullable, Rule::Boolean]);
    })?;
    let side = if input.text("type") == Some("income") {
        CategoryType::Income
    } else {
        CategoryType::Expense
    };
    let compare = input.text("compare").is_some_and(boolean_input);

    cashflow_json(cashflow_analytics::breakdown(&user, period, side, drill_parent(&input), compare).await?)
}

/// One category with its subcategories in the period against the one before it.
// @parity form-request:App\Http\Requests\Api\CashflowCategoryComparisonRequest
// @parity route:GET /api/cashflow/category
pub async fn category(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = ApiInput::query(&request);
    let category = match input.get("category_id").and_then(uuid_value) {
        Some(id) => {
            Category::query()
                .filter(Category::id.eq(id) & Category::user_id.eq(user.id) & Category::not_deleted())
                .first()
                .await?
        }
        None => None,
    };
    let exists = |_: &Value| {
        category
            .is_none()
            .then(|| "The selected :attribute is invalid.".to_owned())
    };
    let period = validated_period(&input, |validator| {
        validator.field(
            "category_id",
            &[Rule::Required, Rule::Check(&uuid), Rule::Exists(&exists)],
        );
    })?;
    let category = category.or_abort(404)?;

    cashflow_json(cashflow_analytics::category_comparison(&user, period, &category).await?)
}

/// Every monthly goal added up for one month, with the months before it; `data` is null when no
/// monthly goal ran in any of them.
// @parity form-request:App\Http\Requests\Api\MonthlySavingsTotalsRequest
// @parity route:GET /api/cashflow/monthly-savings
pub async fn monthly_savings(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<MonthQuery>,
) -> laravel::Result<Response> {
    let mut input = RawInput::default();
    let month = match non_blank(query.month.as_deref()) {
        None => {
            input.reject("month", "The month field is required.");
            None
        }
        Some(month) => {
            let first = year_month_start(month);
            if first.is_none() {
                input.reject("month", "The month field must match the format Y-m.");
            }
            first
        }
    };
    let month = input.validated(month)?;

    cashflow_json(json!({ "data": monthly::totals_for_month(&user, month).await? }))
}

fn cashflow_json(data: Value) -> laravel::Result<Response> {
    Ok(private(Json(data).into_response()))
}

/// `date_format:Y-m`, as the month's 1st.
fn year_month_start(value: &str) -> Option<Date> {
    (value.len() == 7).then(|| strict_day(&format!("{value}-01"))).flatten()
}
