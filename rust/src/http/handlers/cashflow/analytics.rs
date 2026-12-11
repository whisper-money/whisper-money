//! `App\Http\Controllers\Api\CashflowAnalyticsController`: the cashflow page's figures, never
//! cached (`Cache-Control: no-store, private`).
//!
//! Partial: see [`crate::rules::RawInput::date`] for the dates every action reads differently.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::non_blank;
use crate::enums::CategoryType;
use crate::http::handlers::dashboard::Range;
use crate::http::handlers::private;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, User};
use crate::rules::{RawInput, laravel_uuid, parse_day, php_int, strict_day};
use crate::services::cashflow_analytics::{self, MAX_TREND_MONTHS};
use crate::services::period::Period;
use crate::services::savings_goals::monthly;

#[laravel::query]
pub struct SankeyQuery {
    from: Option<String>,
    to: Option<String>,
    parent: Option<String>,
    category_id: Option<String>,
}

#[laravel::query]
pub struct TrendQuery {
    months: Option<String>,
    from: Option<String>,
    to: Option<String>,
    category_id: Option<String>,
}

#[laravel::query]
pub struct BreakdownQuery {
    from: Option<String>,
    to: Option<String>,
    r#type: Option<String>,
    parent: Option<String>,
    compare: Option<String>,
}

#[laravel::query]
pub struct CategoryQuery {
    from: Option<String>,
    to: Option<String>,
    category_id: Option<String>,
}

#[laravel::query]
pub struct MonthQuery {
    month: Option<String>,
}

// @parity route:GET /api/cashflow/summary partial
pub async fn summary(
    Authenticated(user): Authenticated<User>,
    Query(range): Query<Range>,
) -> laravel::Result<Response> {
    let (from, to) = range.validated()?;

    cashflow_json(cashflow_analytics::summary(&user, Period::new(from, to)).await?)
}

// @parity route:GET /api/cashflow/sankey partial
pub async fn sankey(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<SankeyQuery>,
) -> laravel::Result<Response> {
    let range = Range::new(query.from, query.to);
    let mut parent = None;
    let mut isolated = None;
    let (from, to) = range.validated_with(|input| {
        parent = drill_parent(input, query.parent.as_deref());
        isolated = optional_uuid(input, "category_id", "category id", query.category_id.as_deref());
    })?;

    cashflow_json(cashflow_analytics::sankey(&user, Period::new(from, to), parent, isolated).await?)
}

// @parity route:GET /api/cashflow/trend partial
pub async fn trend(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<TrendQuery>,
) -> laravel::Result<Response> {
    let mut input = RawInput::default();
    let months = non_blank(query.months.as_deref()).and_then(|months| trend_months(&mut input, months));
    let from = optional_date(&mut input, "from", query.from.as_deref());
    let to = optional_date(&mut input, "to", query.to.as_deref());
    let isolated = optional_uuid(&mut input, "category_id", "category id", query.category_id.as_deref());
    input.validated(Some(()))?;

    let (start, end) = match (from, to) {
        (Some(from), Some(to)) => (from.first_of_month(), to.last_of_month()),
        (_, to) => {
            let end = to.unwrap_or_else(|| laravel::now().date()).last_of_month();
            let months = months.unwrap_or(12);
            (end.first_of_month().saturating_sub((months - 1).months()), end)
        }
    };

    let data = cashflow_analytics::trend(&user, start, end, isolated).await?;

    cashflow_json(json!({ "data": data }))
}

// @parity route:GET /api/cashflow/breakdown partial
pub async fn breakdown(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<BreakdownQuery>,
) -> laravel::Result<Response> {
    let range = Range::new(query.from, query.to);
    let mut side = None;
    let mut parent = None;
    let mut compare = None;
    let (from, to) = range.validated_with(|input| {
        side = match non_blank(query.r#type.as_deref()) {
            None => {
                input.reject("type", "The type field is required.");
                None
            }
            Some("income") => Some(CategoryType::Income),
            Some("expense") => Some(CategoryType::Expense),
            Some(_) => {
                input.reject("type", "The selected type is invalid.");
                None
            }
        };
        parent = drill_parent(input, query.parent.as_deref());
        compare = non_blank(query.compare.as_deref()).and_then(|compare| match compare {
            "1" => Some(true),
            "0" => Some(false),
            _ => {
                input.reject("compare", "The compare field must be true or false.");
                None
            }
        });
    })?;

    cashflow_json(
        cashflow_analytics::breakdown(
            &user,
            Period::new(from, to),
            side.or_abort(422)?,
            parent,
            compare.unwrap_or(false),
        )
        .await?,
    )
}

/// One category with its subcategories in the period against the one before it.
// @parity form-request:App\Http\Requests\Api\CashflowCategoryComparisonRequest partial
// @parity route:GET /api/cashflow/category partial
pub async fn category(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<CategoryQuery>,
) -> laravel::Result<Response> {
    let field = non_blank(query.category_id.as_deref());
    let id = field.and_then(laravel_uuid);
    let category = match id {
        Some(id) => {
            Category::query()
                .filter(Category::id.eq(id) & Category::user_id.eq(user.id) & Category::not_deleted())
                .first()
                .await?
        }
        None => None,
    };

    let range = Range::new(query.from, query.to);
    let (from, to) = range.validated_with(|input| match (field, id, &category) {
        (None, _, _) => input.reject("category_id", "The category id field is required."),
        (Some(_), None, _) => input.reject("category_id", "The category id field must be a valid UUID."),
        (Some(_), Some(_), None) => input.reject("category_id", "The selected category id is invalid."),
        _ => {}
    })?;
    let category = category.or_abort(404)?;

    cashflow_json(cashflow_analytics::category_comparison(&user, Period::new(from, to), &category).await?)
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

/// `nullable|uuid`: the id, or `None` when absent or invalid (which fails the request).
fn optional_uuid(input: &mut RawInput, field: &str, attribute: &str, value: Option<&str>) -> Option<Uuid> {
    let id = laravel_uuid(non_blank(value)?);
    if id.is_none() {
        input.reject(field, &format!("The {attribute} field must be a valid UUID."));
    }

    id
}

/// The drilled parent (`nullable|uuid`). PHP looks it up among the category ids as a string, so an
/// id not written as PHP stores ids (lower case) matches no category: the nil id, which no category
/// has, stands in for it.
fn drill_parent(input: &mut RawInput, value: Option<&str>) -> Option<Uuid> {
    let id = optional_uuid(input, "parent", "parent", value)?;

    Some(if non_blank(value) == Some(id.to_string().as_str()) {
        id
    } else {
        Uuid::nil()
    })
}

/// `nullable|date`: the day, or `None` when absent or invalid (which fails the request).
fn optional_date(input: &mut RawInput, field: &str, value: Option<&str>) -> Option<Date> {
    let day = parse_day(non_blank(value)?);
    if day.is_none() {
        input.reject(field, &format!("The {field} field must be a valid date."));
    }

    day
}

/// `nullable|integer|min:1|max:24`.
fn trend_months(input: &mut RawInput, value: &str) -> Option<i32> {
    let Some(months) = php_int(value) else {
        input.reject("months", "The months field must be an integer.");
        return None;
    };
    if months < 1 {
        input.reject("months", "The months field must be at least 1.");
        return None;
    }
    if months > i64::from(MAX_TREND_MONTHS) {
        input.reject(
            "months",
            &format!("The months field must not be greater than {MAX_TREND_MONTHS}."),
        );
        return None;
    }

    i32::try_from(months).ok()
}

/// `date_format:Y-m`, as the month's 1st.
fn year_month_start(value: &str) -> Option<Date> {
    (value.len() == 7).then(|| strict_day(&format!("{value}-01"))).flatten()
}
