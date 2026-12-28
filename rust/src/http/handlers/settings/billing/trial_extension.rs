//! `App\Http\Controllers\TrialExtensionController`, where the email to someone who cancelled during their
//! trial offers two more weeks: the page says what taking them does, and only its button changes anything,
//! so a mail scanner opening the link is harmless.

use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rules, ValidRequest, ValidatesRequest};
use serde_json::json;

use super::to_billing;
use crate::actions::subscriptions::{self, TRIAL_EXTENSION_DAYS, extended_trial_end};
use crate::config::subscriptions::Subscriptions;
use crate::http::handlers::translate;
use crate::models::{User, model_date};
use crate::services::cancellation_offers::{CancellationOffers, extendable_canceled_trial};
use crate::services::subscribed_plan;

/// There is nothing to choose: the length is fixed and the subscription is the user's own.
// @parity form-request:App\Http\Requests\ExtendCanceledTrialRequest
#[laravel::input]
pub struct TakenExtension {}

impl ValidatesRequest for TakenExtension {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(Subscriptions::current().await?.enabled)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules)
    }
}

/// Never asks Stripe about the subscription. Once the extension no longer applies the page says so, and
/// offers to keep the plan while it is set to cancel.
// @parity route:GET /settings/billing/extend-trial
// @parity inertia:subscription/extend-trial
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    if !Subscriptions::current().await?.enabled {
        return Ok(Redirect::to(laravel::url::to("/dashboard")).into_response());
    }

    let extension = match extendable_canceled_trial(&user).await? {
        Some(subscription) => Some(json!({
            "days": TRIAL_EXTENSION_DAYS,
            "trialEndsAt": subscription.trial_ends_at.map(extended_trial_end).map(model_date::iso8601),
            "plan": subscribed_plan::of(&user, &subscription).await?,
        })),
        None => None,
    };
    let current = user.default_subscription().await?;
    let is_ending = current.as_ref().is_some_and(|current| current.on_grace_period());

    Ok(inertia::render(
        "subscription/extend-trial",
        props! {
            extension => extension,
            canKeepPlan => is_ending && !user.cannot_use_stripe().await?,
            planIsOn => !is_ending && current.is_some_and(|current| current.is_valid()),
        },
    )
    .into_response())
}

/// Extends the trial and takes back the cancellation, in one Stripe update. Stripe is asked first whether
/// the subscription carries a discount or a pause.
// @parity route:POST /settings/billing/extend-trial
pub async fn store(
    Authenticated(user): Authenticated<User>,
    _input: ValidRequest<TakenExtension>,
) -> laravel::Result<Response> {
    let Some(mut subscription) = extendable_canceled_trial(&user).await? else {
        return Ok(no_longer_available());
    };
    if CancellationOffers::new(&user, &subscription)
        .trial_extension()
        .await?
        .is_none()
    {
        return Ok(no_longer_available());
    }

    let trial_ends_at = match subscriptions::extend_trial(&user, &mut subscription, true).await {
        Err(error) => {
            subscriptions::report_stripe_error(error)?;

            return Ok(refused(
                "We could not update your plan. Please try again in a few minutes.",
            ));
        }
        Ok(None) => return Ok(no_longer_available()),
        Ok(Some(trial_ends_at)) => trial_ends_at,
    };

    Ok(to_billing()
        .with(
            "success",
            translate("Done: your trial now ends on :date and your plan is back on.")
                .replace(":date", &user.local_date(trial_ends_at)),
        )
        .into_response())
}

fn no_longer_available() -> Response {
    refused("This offer is no longer available on your plan.")
}

fn refused(message: &str) -> Response {
    Redirect::to(laravel::url::to("/settings/billing/extend-trial"))
        .with_errors(InvalidInput::new().with("trial_extension", translate(message)))
        .into_response()
}
