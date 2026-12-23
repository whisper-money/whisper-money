//! The way to Stripe's checkout, with the plan, the price, the trial and the one discount it
//! carries, and the way back from it.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::time::{SignedDuration, ToSpan, tz};
use serde_json::Value;

use crate::config::subscriptions::Subscriptions;
use crate::enums::UpsellSource;
use crate::http::handlers::api_v1::enum_value;
use crate::models::{User, UserLead};
use crate::pricing;
use crate::services::stripe::Stripe;
use crate::services::stripe_checkout::{Checkout, Discount, is_missing_resource};
use crate::services::stripe_prices;

/// Where a checkout started mid-onboarding comes back to.
const RETURN_SESSION_KEY: &str = "subscription.onboarding_return";

/// `subscriptions.second_offer_coupon.eligible_days`.
const SECOND_OFFER_ELIGIBLE_DAYS: i64 = 7;

#[laravel::query]
pub struct CheckoutQuery {
    plan: Option<Value>,
    tier: Option<Value>,
    source: Option<Value>,
    preselected_plan: Option<Value>,
}

/// Sends the user to Stripe to buy a plan.
// @parity route:GET /subscribe/checkout
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    Query(query): Query<CheckoutQuery>,
) -> laravel::Result<Response> {
    // A seeded plan has no Stripe customer behind it.
    if user.cannot_use_stripe().await? {
        laravel::abort!(403, "Checkout is not available on this account.");
    }

    let subscriptions = Subscriptions::current().await?;
    let is_latam = query.tier.as_ref().and_then(Value::as_str) == Some(pricing::LATAM_TIER);
    // The browser only asks for the regional price: the tier the user was placed in decides, and is
    // refused rather than swapped for a price they didn't pick.
    if is_latam && pricing::offered_tier(&subscriptions, user.price_arm.as_deref()) != pricing::LATAM_TIER {
        laravel::abort!(403, "This price is not available on this account.");
    }
    let tier = if is_latam {
        pricing::LATAM_TIER
    } else {
        pricing::DEFAULT_TIER
    };
    let plan = match &query.plan {
        Some(plan) => plan.as_str().and_then(pricing::known_plan),
        None => pricing::known_plan(&subscriptions.default_plan),
    };
    let Some(plan) = plan else {
        laravel::abort!(400, "Invalid plan selected");
    };

    let lookup_key = pricing::lookup_key(plan, tier);
    // Charging something else instead is never the right fallback.
    let Some(price_id) = stripe_prices::price_id(lookup_key).await? else {
        laravel::abort!(
            500,
            "Stripe price not found for lookup key '{lookup_key}'. Run `php artisan stripe:sync-prices`."
        );
    };

    // A return left by an earlier checkout must not send this one, if canceled, into the wizard.
    session.forget(RETURN_SESSION_KEY);

    let source = query
        .source
        .as_ref()
        .and_then(|source| serde_json::from_value::<UpsellSource>(source.clone()).ok());
    if let Some(source) = source {
        remember_intent(&user, &session, source).await?;
    }

    let checkout = Checkout {
        price_id,
        trial_end: trial_end(plan)?,
        metadata: metadata(&query, source, is_latam),
        discount: Discount::TypedByHand,
    };
    let page = open(&mut user, checkout, &subscriptions, source, plan, is_latam).await?;

    Ok(Redirect::to(page).status(303).into_response())
}

/// Opens the checkout with the one discount it carries. The second offer's coupon replaces both the
/// lead's code and the box to type one in, and the subscription is tagged with it only when applied.
async fn open(
    user: &mut User,
    mut checkout: Checkout,
    subscriptions: &Subscriptions,
    source: Option<UpsellSource>,
    plan: &str,
    is_latam: bool,
) -> laravel::Result<String> {
    if let Some(coupon) = second_offer_coupon(user, subscriptions, source, is_latam).await? {
        checkout.metadata.push(("second_offer_coupon", coupon.clone()));
        checkout.discount = Discount::Coupon(coupon);

        match checkout.open(user).await {
            // A coupon missing from Stripe must never cost the sale: the user checks out at the
            // normal price, which is what Stripe's own page then shows them.
            Err(error) if is_missing_resource(&error) => laravel::report(error),
            opened => return opened,
        }
        checkout.metadata.pop();
    }

    // A lead's code was issued against the standard price, and Stripe refuses a code that doesn't
    // apply to the price being bought.
    let code = if is_latam {
        None
    } else {
        lead_promotion_code(user, plan).await?
    };
    checkout.discount = code.map_or(Discount::TypedByHand, Discount::PromotionCode);

    checkout.open(user).await
}

/// The end of the last day of the trial, so the whole days Stripe's page counts are the ones sold.
fn trial_end(plan: &str) -> laravel::Result<i64> {
    let last_day = laravel::now()
        .timestamp()
        .to_zoned_datetime(tz::TimeZone::UTC)
        .checked_add(pricing::trial_days(plan).days())?;

    Ok(last_day.end_of_day()?.timestamp().as_second())
}

/// What the subscription is tagged with in Stripe: the upsell point, the plan the picker had
/// preselected and the regional price. The webhooks store the first two. An unknown plan is
/// dropped: a bad measurement must never cost a sale.
fn metadata(query: &CheckoutQuery, source: Option<UpsellSource>, is_latam: bool) -> Vec<(&'static str, String)> {
    let preselected = query
        .preselected_plan
        .as_ref()
        .and_then(Value::as_str)
        .and_then(pricing::known_plan);

    [
        source.map(|source| ("upsell_source", enum_value(source))),
        preselected.map(|plan| ("preselected_plan", plan.to_owned())),
        is_latam.then(|| ("price_tier", pricing::LATAM_TIER.to_owned())),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What a checkout carries over Stripe and back: the AI consent its screen disclosed, recorded where
/// the user gave it (it does nothing without a plan), and the onboarding step to return to.
async fn remember_intent(user: &User, session: &Session, source: UpsellSource) -> laravel::Result<()> {
    if source.grants_ai_consent() {
        user.record_ai_consent().await?;
    }
    if let Some(step) = source.onboarding_return() {
        session.put(RETURN_SESSION_KEY, step);
    }

    Ok(())
}

/// The coupon of the second offer's own checkout, at the standard price, for a user shown the dialog
/// this week who never had a subscription: `SecondOfferDiscount::couponFor()`.
async fn second_offer_coupon(
    user: &User,
    subscriptions: &Subscriptions,
    source: Option<UpsellSource>,
    is_latam: bool,
) -> laravel::Result<Option<String>> {
    let coupon = &subscriptions.second_offer_coupon;
    if source != Some(UpsellSource::SecondOffer) || is_latam || coupon.trim().is_empty() {
        return Ok(None);
    }

    let since = laravel::now().timestamp() - SignedDuration::from_hours(24 * SECOND_OFFER_ELIGIBLE_DAYS);
    if user.second_offer_shown_at.is_none_or(|shown_at| shown_at < since) || user.subscriptions().exists().await? {
        return Ok(None);
    }

    Ok(Some(coupon.clone()))
}

/// Stripe's id of the promotion code the user was promised as a lead for this plan, if any.
async fn lead_promotion_code(user: &User, plan: &str) -> laravel::Result<Option<String>> {
    let Some(lead) = UserLead::first_where(UserLead::email.eq(&user.email)).await? else {
        return Ok(None);
    };
    let code = if plan == "monthly" {
        lead.promo_code_monthly
    } else {
        lead.promo_code_yearly
    };
    let Some(code) = code.filter(|code| !matches!(code.as_str(), "" | "0")) else {
        return Ok(None);
    };

    // The user then types a code by hand, if Stripe can't be asked.
    let codes = Stripe::new()
        .get(
            "/v1/promotion_codes",
            &[("code", code.as_str()), ("active", "true"), ("limit", "1")],
        )
        .await
        .unwrap_or_default();

    Ok(codes["data"][0]["id"].as_str().map(str::to_owned))
}

/// Stripe's landing page, which waits for the subscription to exist here before moving on: a user who
/// paid mid-onboarding would otherwise meet the gate they just paid to get past.
// @parity route:GET /subscribe/success
// @parity inertia:subscription/success
pub async fn success(Authenticated(user): Authenticated<User>, session: Session) -> Page {
    inertia::render(
        "subscription/success",
        props! { continueUrl => pull_onboarding_return(&user, &session) },
    )
}

/// Where a user who backs out of the checkout goes: the onboarding step they left, or the paywall.
// @parity route:GET /subscribe/cancel
pub async fn cancel(Authenticated(user): Authenticated<User>, session: Session) -> Redirect {
    Redirect::to(pull_onboarding_return(&user, &session).unwrap_or_else(|| laravel::url::to("/subscribe")))
}

/// The onboarding step a checkout started from, taken once. None for a checkout started anywhere
/// else, or a user who has finished the onboarding meanwhile.
fn pull_onboarding_return(user: &User, session: &Session) -> Option<String> {
    let step: Value = session.pull(RETURN_SESSION_KEY)?;
    if user.is_onboarded() {
        return None;
    }

    let query: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(
            step.as_object()?
                .iter()
                .filter_map(|(name, value)| Some((name, value.as_str()?))),
        )
        .finish();

    Some(laravel::url::to(&format!("/onboarding?{query}")))
}
