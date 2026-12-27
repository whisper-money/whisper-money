//! Cancelling, right now, a subscription whose charge failed. Stripe's portal is no reliable way out
//! of it (one whose first payment never came isn't even listed there), and someone who only wants
//! the charges to stop shouldn't have to delete the account.

use laravel::prelude::*;

use super::{refused, to_billing};
use crate::actions::subscriptions;
use crate::http::handlers::translate;
use crate::models::User;

// @parity route:POST /settings/billing/cancel-unpaid
pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    if let Some(mut subscription) = user.unpaid_subscription().await?
        && let Err(error) = subscriptions::cancel_now(&user, &mut subscription).await
    {
        subscriptions::report_stripe_error(error)?;

        return Ok(refused(
            "subscription",
            translate("We could not cancel your subscription. Please try again in a few minutes."),
        ));
    }

    Ok(to_billing().into_response())
}
