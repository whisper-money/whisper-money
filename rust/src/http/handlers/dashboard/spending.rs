//! The dashboard's spending figures over a range: the expense total and the top categories.

use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::Range;
use crate::models::User;
use crate::services::category_spending;
use crate::services::period::Period;

/// The range's top categories, drilled into `parent` when it is given.
#[laravel::query]
pub struct CategoryRange {
    from: Option<String>,
    to: Option<String>,
    parent: Option<String>,
}

/// What was spent on expense categories in the range and in the period before
/// (`monthlySpending`): `{current, previous}`, never below 0.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/monthly-spending partial
pub async fn monthly(
    Authenticated(user): Authenticated<User>,
    Query(range): Query<Range>,
) -> laravel::Result<Json<Value>> {
    let (from, to) = range.validated()?;
    let period = Period::new(from, to);

    Ok(Json(json!({
        "current": category_spending::expense_total(&user, period).await?,
        "previous": category_spending::expense_total(&user, period.previous()).await?,
    })))
}

/// The range's ten top spending categories up the tree, each against the period before
/// (`topCategories`): with `parent`, that category's children and what sits on it directly.
///
/// Partial: see [`crate::rules::RawInput::date`] for the dates it reads differently.
// @parity route:GET /api/dashboard/top-categories partial
pub async fn categories(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<CategoryRange>,
) -> laravel::Result<Json<Vec<Value>>> {
    let parent = query.parent.filter(|parent| !parent.is_empty());
    let parent_id = parent.as_deref().map(laravel_uuid);
    let range = Range {
        from: query.from,
        to: query.to,
    };
    let (from, to) = range.validated_with(|input| {
        if parent_id.is_some_and(|id| id.is_none()) {
            input.reject("parent", "The parent field must be a valid UUID.");
        }
    })?;

    let spending = category_spending::compared_expense(&user, Period::new(from, to), parent_id.flatten()).await?;

    Ok(Json(spending.categories))
}

/// A UUID as Laravel's `uuid` rule reads one: 8-4-4-4-12 hex digits, nothing else.
fn laravel_uuid(text: &str) -> Option<Uuid> {
    let shaped = text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });

    shaped.then(|| Uuid::parse_str(text).ok()).flatten()
}
