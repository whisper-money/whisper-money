//! Taking back a cancellation the user scheduled: the plan carries on, and a trial still converts on
//! the day it was always going to.

use laravel::prelude::*;

use super::{refused, to_billing};
use crate::actions::subscriptions;
use crate::http::handlers::translate;
use crate::models::User;

// @parity route:POST /settings/billing/resume
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let subscription = user
        .default_subscription()
        .await?
        .filter(|subscription| subscription.on_grace_period());
    let Some(mut subscription) = subscription else {
        return Ok(nothing_to_undo());
    };
    if user.cannot_use_stripe().await? {
        return Ok(nothing_to_undo());
    }

    if let Err(error) = subscriptions::resume(&mut subscription).await {
        subscriptions::report_stripe_error(error)?;

        return Ok(refused(
            "resume",
            translate("We could not keep your plan. Please try again in a few minutes."),
        ));
    }

    Ok(to_billing()
        .with("success", translate("Your plan is back on. Nothing else changes."))
        .into_response())
}

fn nothing_to_undo() -> Response {
    refused("resume", translate("There is no cancellation to undo on this plan."))
}
