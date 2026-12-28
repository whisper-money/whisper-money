//! `App\Http\Controllers\SubscriptionCancellationController`: the in-app cancel flow on the billing
//! page. Why the user is leaving, one offer matched to that (and at most one to fall back on), then a
//! cancellation at the end of the period. Every run is kept as a `CancellationSurveyResponse`.

pub mod confirmation;
pub mod monthly_plan;
pub mod pause;
pub mod retention_coupon;
pub mod trial_extension;
pub mod yearly_plan;

use laravel::cache;
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::validation::{Rule, Rules, ValidRequest, ValidatesRequest};
use serde_json::{Value, json};

use super::refused;
use crate::actions::subscriptions;
use crate::config::subscriptions::Subscriptions;
use crate::enums::{CancellationOffer, CancellationReason};
use crate::http::handlers::api_v1::enum_values;
use crate::http::handlers::translate;
use crate::models::{CancellationSurveyResponse, Subscription, User, model_date};
use crate::services::cancellation_offers::{CancellationOffers, cancellable_subscription};

const MAX_DETAILS_LENGTH: usize = 1000;

/// PHP's figure: a lock that outlives a crash is gone soon. A step Stripe keeps waiting for longer loses
/// it, and another could then start.
const STEP_LOCK_SECONDS: i64 = 30;

// @parity form-request:App\Http\Requests\StoreCancellationSurveyResponseRequest
#[laravel::input]
pub struct CancellationSurvey {
    reason: Option<Value>,
    details: Option<Value>,
}

impl ValidatesRequest for CancellationSurvey {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(Subscriptions::current().await?.enabled)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules
            .field(
                "reason",
                [Rule::required(), Rule::one_of(enum_values(&CancellationReason::ALL))],
            )
            .field("details", [Rule::string(), Rule::max_length(MAX_DETAILS_LENGTH)]))
    }
}

/// Stores the reason and answers with what comes next: the offers for it and the day the plan would
/// stop. JSON rather than a redirect, as the flow stays open in its dialog.
// @parity route:POST /settings/billing/cancellation
pub async fn store(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<CancellationSurvey>,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let (survey, _) = input.into_parts();
    let reason: CancellationReason = serde_json::from_value(survey.reason.unwrap_or_default())?;
    let details = survey
        .details
        .as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|details| !details.is_empty())
        .map(str::to_owned);

    let Some(subscription) = cancellable_subscription(&user).await? else {
        laravel::abort!(409, "There is no subscription to cancel on this account.");
    };
    let available = CancellationOffers::new(&user, &subscription);
    let offers = available.matching(reason).await?;

    let response = create!(CancellationSurveyResponse {
        user_id: user.id,
        stripe_subscription_id: &subscription.stripe_id,
        reason: reason,
        details: details,
        offer_shown: offers
            .first()
            .map(|offer| serde_json::from_value::<CancellationOffer>(offer["offer"].clone()))
            .transpose()?,
        on_trial: subscription.on_trial(),
    })
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": response.id,
            "offers": offers,
            "endsAt": available.ends_at().await?.map(model_date::iso8601),
            "onTrial": subscription.on_trial(),
            // Inside a pause the cancellation ends the plan today.
            "paused": subscription.is_paused(),
        })),
    ))
}

/// Runs one step that ends the flow, on the open answer in the URL and the subscription it was given
/// for, and never twice at once: two tabs must not both reach Stripe (a yearly switch and a
/// cancellation, say), so the answer is locked and read once the lock is held: `takeStep()`.
///
/// Someone else's answer is not found. A subscription that has changed since the answer isn't the one
/// the user was answering about.
async fn take_step(
    user: &User,
    answer: &str,
    step: impl AsyncFnOnce(&mut CancellationSurveyResponse, &mut Subscription) -> laravel::Result<Response>,
) -> laravel::Result<Response> {
    let Ok(id) = answer.parse::<Uuid>() else {
        return Err(laravel::abort(404));
    };
    if !Subscriptions::current().await?.enabled {
        return Err(laravel::abort(403));
    }
    let own = || {
        user.cancellation_survey_responses()
            .filter(CancellationSurveyResponse::id.eq(id))
            .first_or_fail()
    };
    own().await?;

    let lock = cache::lock(&format!("cancellation-flow:{id}"), STEP_LOCK_SECONDS.seconds())?;
    if !lock.acquire().await? {
        laravel::abort!(409, "This cancellation flow is already being handled.");
    }

    let taken = async {
        let mut response = own().await?;
        let subscription = cancellable_subscription(user)
            .await?
            .filter(|subscription| response.is_pending() && subscription.stripe_id == response.stripe_subscription_id);
        let Some(mut subscription) = subscription else {
            laravel::abort!(409, "This subscription can no longer be changed from here.");
        };

        step(&mut response, &mut subscription).await
    }
    .await;
    lock.release().await?;

    taken
}

fn no_longer_available() -> Response {
    refused(
        "cancellation",
        translate("This offer is no longer available on your plan."),
    )
}

/// What the user is told when Stripe wouldn't change their plan.
fn not_updated(error: laravel::Error) -> laravel::Result<Response> {
    subscriptions::report_stripe_error(error)?;

    Ok(refused(
        "cancellation",
        translate("We could not update your plan. Please try again in a few minutes."),
    ))
}
