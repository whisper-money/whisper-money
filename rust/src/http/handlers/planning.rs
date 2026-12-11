//! The order of the Planning list, which mixes budgets and savings goals
//! (`BudgetController::reorder`).

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, ValidRequest};

use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::models::{Budget, SavingsGoal, User};

/// One row of the list: which table it lives in and its id.
#[laravel::input]
pub struct PlanningItem {
    #[validate(required, one_of("budget", "goal"))]
    r#type: String,
    #[validate(required)]
    id: String,
}

/// `ReorderPlanningItemsRequest`. Each id must name a live row of the user's in the table its own
/// `type` names, which [`update`] checks once the shape is valid.
// @parity form-request:App\Http\Requests\ReorderPlanningItemsRequest
#[laravel::input]
#[validate(authenticated)]
pub struct ReorderPlanningItems {
    #[validate(required)]
    items: Vec<PlanningItem>,
}

/// Gives every row the position of its place in the list. A `NULL` position means "never
/// dragged": one drag numbers every live row and the list is manual from then on.
// @parity route:PATCH /planning/reorder
pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<ReorderPlanningItems>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();

    let mut errors = InvalidInput::new();
    let mut rows = Vec::with_capacity(form.items.len());
    for (index, item) in form.items.iter().enumerate() {
        let id = item.id.parse::<Uuid>().ok();
        let is_goal = item.r#type == "goal";
        let owned = match id {
            Some(id) if is_goal => {
                SavingsGoal::query()
                    .filter(SavingsGoal::id.eq(id) & SavingsGoal::user_id.eq(user.id) & SavingsGoal::not_deleted())
                    .exists()
                    .await?
            }
            Some(id) => {
                Budget::query()
                    .filter(Budget::id.eq(id) & Budget::user_id.eq(user.id) & Budget::not_deleted())
                    .exists()
                    .await?
            }
            None => false,
        };
        match id {
            Some(id) if owned => rows.push((is_goal, id)),
            _ => {
                errors.add(format!("items.{index}.id"), "The selected id is invalid.");
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    // One update per row, as PHP does: fine for the handful of budgets and goals a user has.
    for (position, (is_goal, id)) in rows.into_iter().enumerate() {
        let position = u32::try_from(position)?;
        if is_goal {
            SavingsGoal::query()
                .filter(SavingsGoal::id.eq(id) & SavingsGoal::user_id.eq(user.id) & SavingsGoal::not_deleted())
                .update()
                .position(position)
                .await?;
        } else {
            Budget::query()
                .filter(Budget::id.eq(id) & Budget::user_id.eq(user.id) & Budget::not_deleted())
                .update()
                .position(position)
                .await?;
        }
    }

    Ok(back(&request))
}
