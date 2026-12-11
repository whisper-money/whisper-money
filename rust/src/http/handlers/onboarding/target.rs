//! `OnboardingController::target`: the number the target step landed on, turned into the budget
//! that holds it.

use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::Valid;
use serde_json::{Map, json};

use super::answers::remember;
use crate::enums::{BudgetExpenseType, BudgetPeriodType, RolloverType};
use crate::http::handlers::translate;
use crate::models::User;
use crate::services::budgets::{self, BudgetChanges, NewBudget};
use crate::services::dashboards::catch_all_budget;
use crate::services::onboarding_reveal;

/// `StoreOnboardingTargetRequest`. The amount is in the minor units of the user's currency; the
/// ceiling isn't the stepper's range, which derives from their spending, it only keeps a
/// hand-rolled request from writing something absurd.
// @parity form-request:App\Http\Requests\StoreOnboardingTargetRequest
#[laravel::input]
#[validate(anyone)]
pub struct OnboardingTarget {
    #[validate(required, min_value(1), max_value(100_000_000))]
    amount: i64,
    #[validate(required)]
    warn: bool,
}

/// The target is what the user keeps back; the budget's limit is what is left of the month they
/// actually spent once it is set aside. A catch-all, so every movement counts towards it. A user
/// who already has one keeps it (a reload must not leave two budgets claiming the same movements),
/// but its limit moves to the one the step just showed.
// @parity route:POST /onboarding/target
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<OnboardingTarget>,
) -> laravel::Result<Response> {
    let spent = onboarding_reveal::spending(&user)
        .await?
        .and_then(|spending| spending["spent"].as_i64());
    let Some(spent) = spent else {
        return Ok(refusal("No spending to build a target on."));
    };
    if form.amount >= spent {
        return Ok(refusal("A target has to leave something to spend."));
    }

    let limit = spent - form.amount;
    let mut budget = match catch_all_budget(&user).await? {
        Some(mut existing) => {
            budgets::update(&mut existing, BudgetChanges::default(), Some(limit)).await?;
            existing
        }
        None => {
            let monthly_spending = NewBudget {
                name: translate("Monthly spending"),
                period_type: BudgetPeriodType::Monthly,
                period_start_day: Some(1),
                rollover_type: RolloverType::Reset,
                expense_type: BudgetExpenseType::Variable,
                is_catch_all: true,
            };
            budgets::create(&user, monthly_spending, limit, &[], &[]).await?
        }
    };

    // From the toggle rather than the account default: the row that says "warn me before I
    // overspend" is the row that decides it.
    update!(budget {
        notify_on_close_to_limit: form.warn,
        notify_on_over_limit: form.warn,
    })
    .await?;

    // Only once the budget behind it exists: the closing step reads it back as proof the target
    // is real.
    remember(&mut user, Map::from_iter([("target".to_owned(), json!(form.amount))])).await?;

    Ok(Json(json!({ "target": form.amount, "budget_id": budget.id })).into_response())
}

fn refusal(message: &str) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "message": translate(message) })),
    )
        .into_response()
}
