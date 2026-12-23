//! `App\Http\Controllers\SubscriptionPauseController`: "Resume now" on a paused plan, from the billing
//! page and from the paused screen every gated page leads to.

use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::actions::subscriptions;
use crate::http::handlers::translate;
use crate::models::User;
use crate::services::stripe::StripeError;

/// Takes the pause back, and the user to the page it was pressed on: from the paused screen, a plan
/// that is on again moves on to the dashboard by itself.
// @parity route:POST /settings/billing/pause/resume
pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let subscription = user
        .default_subscription()
        .await?
        .filter(|subscription| subscription.has_pause());
    let Some(mut subscription) = subscription else {
        return Ok(back_with_error("There is no pause to undo on this plan."));
    };
    if user.cannot_use_stripe().await? {
        return Ok(back_with_error("There is no pause to undo on this plan."));
    }

    let was_paused = subscription.is_paused();
    if let Err(error) = subscriptions::resume_paused(&mut subscription).await {
        if error
            .downcast_ref::<StripeError>()
            .is_some_and(StripeError::is_card_refusal)
        {
            return Ok(back_with_error(
                "We could not take the payment, so your plan is still paused. Check your payment method under Manage Subscription and try again.",
            ));
        }
        subscriptions::report_stripe_error(error)?;

        return Ok(back_with_error(
            "We could not resume your plan. Please try again in a few minutes.",
        ));
    }

    let message = if was_paused {
        "Welcome back: Standard is on again."
    } else {
        "Your plan will not pause. It renews as usual."
    };

    Ok(Redirect::back().with("success", translate(message)).into_response())
}

fn back_with_error(message: &str) -> Response {
    Redirect::back()
        .with_errors(InvalidInput::new().with("pause", translate(message)))
        .into_response()
}
