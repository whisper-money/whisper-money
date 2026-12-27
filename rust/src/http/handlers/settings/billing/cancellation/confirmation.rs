//! The user goes ahead: the plan is cancelled at the end of its period, and the billing page then shows
//! the way to take that back.

use laravel::prelude::*;

use super::super::{refused, to_billing};
use super::take_step;
use crate::actions::subscriptions;
use crate::http::handlers::translate;
use crate::models::User;

// @parity route:POST /settings/billing/cancellation/{cancellationSurveyResponse}/cancel
// @parity form-request:App\Http\Requests\ContinueCancellationFlowRequest
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(answer): Params<String>,
) -> laravel::Result<Response> {
    take_step(&user, &answer, async |response, subscription| {
        if let Err(error) = subscriptions::cancel_at_period_end(subscription, response).await {
            subscriptions::report_stripe_error(error)?;

            return Ok(refused(
                "cancellation",
                translate("We could not cancel your subscription. Please try again in a few minutes."),
            ));
        }
        response.mark_canceled().await?;

        Ok(to_billing().into_response())
    })
    .await
}
