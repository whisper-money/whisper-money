//! `App\Http\Controllers\SubscriptionController`, the billing settings: the plan the user is on, and
//! what they can do about it.

pub mod cancellation;
pub mod monthly_switch;
pub mod pause;
pub mod portal;
pub mod resumption;
pub mod standard_plan;
pub mod trial_extension;
pub mod unpaid_subscription;

use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::config::subscriptions::Subscriptions;
use crate::models::{Subscription, User, model_date};
use crate::pricing;
use crate::services::{cancellation_offers, subscribed_plan};

// @parity route:GET /settings/billing
// @parity inertia:settings/billing
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    if !Subscriptions::current().await?.enabled {
        return Ok(Redirect::to(laravel::url::to("/dashboard")).into_response());
    }

    let subscription = match user.default_subscription().await? {
        Some(subscription) => state(&user, &subscription).await?,
        None => Value::Null,
    };

    Ok(inertia::render(
        "settings/billing",
        props! {
            hasAiConsent => user.has_active_ai_consent().await?,
            hasUnpaidSubscription => user.unpaid_subscription().await?.is_some(),
            paymentConfirmationUrl => user
                .payment_awaiting_confirmation()
                .await?
                .and_then(|invoice| invoice.confirmation_url(None)),
            subscription => subscription,
        },
    )
    .into_response())
}

async fn state(user: &User, subscription: &Subscription) -> laravel::Result<Value> {
    let standard_upgrade = subscribed_plan::standard_upgrade(user, subscription).await?;

    Ok(json!({
        "onTrial": subscription.on_trial(),
        "trialEndsAt": subscription.trial_ends_at.map(model_date::iso8601),
        "onGracePeriod": subscription.on_grace_period(),
        // The end of the trial for one cancelled during it, of the paid period otherwise.
        "endsAt": subscription
            .ends_at
            .filter(|_| subscription.on_grace_period())
            .map(model_date::iso8601),
        "plan": subscribed_plan::of(user, subscription).await?,
        "standardUpgrade": standard_upgrade.map(|plan| pricing::quote(plan, pricing::DEFAULT_TIER)),
        "canCancel": subscribed_plan::takes_changes(user, subscription).await?,
        "pause": subscribed_plan::pause_details(user).await?,
        "monthlySwitch": cancellation_offers::scheduled_monthly_switch(user, subscription).await?,
    }))
}

fn to_billing() -> Redirect {
    Redirect::to(laravel::url::to("/settings/billing"))
}

fn refused(field: &'static str, message: String) -> Response {
    to_billing()
        .with_errors(InvalidInput::new().with(field, message))
        .into_response()
}
