//! The plan a subscriber is actually paying for, read off the Stripe price of their subscription:
//! `App\Services\Subscriptions\SubscribedPlan` and `SubscriptionPauseDetails`.
//!
//! The config only knows lookup keys and a subscription only a price id, so the two are joined
//! through one Stripe call for every tier's keys, cached for a day under PHP's key and in PHP's
//! format: either backend reads what the other wrote.

use std::time::Duration;

use serde_json::{Value, json};

use crate::models::{Subscription, User, php_date};
use crate::pricing;
use crate::services::stripe::{Stripe, StripeError};
use crate::support::php_cache::PhpValues;

const CACHE_KEY: &str = "stripe_lookup_keys_by_price_id";

const CACHED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// How long a failed or empty lookup is kept before Stripe is asked again: an outage doesn't make
/// every page wait on Stripe, nor a missing price stick for a day.
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);

/// The price and billing period the user's subscription pays, or none when Stripe can't tell.
///
/// # Errors
///
/// Fails when the cache or a setting can't be read.
pub async fn of(user: &User, subscription: &Subscription) -> laravel::Result<Option<Value>> {
    Ok(tier_and_plan(user, subscription)
        .await?
        .map(|(tier, plan)| pricing::quote(plan, tier)))
}

/// What the user's subscription pays each period, or none when Stripe can't tell.
///
/// # Errors
///
/// Fails when the cache or a setting can't be read.
pub async fn price_of(user: &User, subscription: &Subscription) -> laravel::Result<Option<f64>> {
    Ok(tier_and_plan(user, subscription)
        .await?
        .map(|(tier, plan)| pricing::price(plan, tier)))
}

/// Whether the user's subscription pays the regional latam price.
///
/// # Errors
///
/// Fails when the cache or a setting can't be read.
pub async fn is_latam(user: &User, subscription: &Subscription) -> laravel::Result<bool> {
    Ok(tier_and_plan(user, subscription)
        .await?
        .is_some_and(|(tier, _)| tier == pricing::LATAM_TIER))
}

/// Whether the user's subscription takes a change of plan or a cancellation: it is running, nothing
/// is due to end it or left unpaid (Stripe would resume the first and refuse the second), and Stripe
/// knows it.
///
/// # Errors
///
/// Fails when a setting or the subscription can't be read.
pub async fn takes_changes(user: &User, subscription: &Subscription) -> laravel::Result<bool> {
    Ok(!user.cannot_use_stripe().await?
        && subscription.is_valid()
        && !subscription.on_grace_period()
        && !subscription.has_incomplete_payment())
}

/// The plan a latam subscriber moves up to at the standard price, which bills over the same period,
/// or none for anyone else: `SwapLatamToStandard::standardPlanFor()`. Whether latam is still offered
/// doesn't matter: someone paying it can always leave it.
///
/// # Errors
///
/// Fails when the subscription, the cache or a setting can't be read.
pub async fn standard_upgrade(user: &User, subscription: &Subscription) -> laravel::Result<Option<&'static str>> {
    if !takes_changes(user, subscription).await? {
        return Ok(None);
    }

    Ok(tier_and_plan(user, subscription)
        .await?
        .filter(|(tier, _)| *tier == pricing::LATAM_TIER)
        .map(|(_, plan)| plan))
}

/// The pause on the user's plan as the paused screen shows it, or none when no pause is set,
/// running or still to come.
///
/// # Errors
///
/// Fails when the subscription, the cache or a setting can't be read.
pub async fn pause_details(user: &User) -> laravel::Result<Option<Value>> {
    let Some(subscription) = user
        .default_subscription()
        .await?
        .filter(|subscription| subscription.is_valid() && subscription.has_pause())
    else {
        return Ok(None);
    };

    Ok(Some(json!({
        "active": subscription.is_paused(),
        "startsAt": subscription.pause_starts_at.map(php_date::iso8601),
        "resumesAt": subscription.pause_resumes_at.map(php_date::iso8601),
        "plan": of(user, &subscription).await?,
    })))
}

/// The tier and the plan the user's subscription pays.
///
/// None means unknown, not standard: a price no tier declares, a seeded subscription, whose price
/// is made up and must never reach Stripe, or a Stripe that can't be reached.
///
/// # Errors
///
/// Fails when the cache or a setting can't be read.
pub async fn tier_and_plan(
    user: &User,
    subscription: &Subscription,
) -> laravel::Result<Option<(&'static str, &'static str)>> {
    if subscription.is_seeded() || user.is_shared_with_the_public().await? {
        return Ok(None);
    }

    Ok(lookup_keys_by_price_id()
        .await?
        .into_iter()
        .find(|(id, _)| Some(id) == subscription.stripe_price.as_ref())
        .and_then(|(_, lookup_key)| pricing::plan_of_lookup_key(&lookup_key)))
}

/// `forgetLookupKeys()`: Stripe is asked again for the prices on the next read.
///
/// # Errors
///
/// Fails when the cache can't be written.
pub async fn forget_lookup_keys() -> laravel::Result<()> {
    PhpValues::database()?.release(CACHE_KEY).await
}

async fn lookup_keys_by_price_id() -> laravel::Result<Vec<(String, String)>> {
    let cache = PhpValues::database()?;
    if let Some(cached) = cache.string_map(CACHE_KEY).await? {
        return Ok(cached);
    }

    let keys = fetch_lookup_keys().await.unwrap_or_else(|error| {
        laravel::report(error);
        Vec::new()
    });
    let lifetime = if keys.is_empty() { RETRY_AFTER } else { CACHED_FOR };
    cache.put_string_map(CACHE_KEY, &keys, lifetime).await?;

    Ok(keys)
}

async fn fetch_lookup_keys() -> Result<Vec<(String, String)>, StripeError> {
    let names: Vec<(String, &str)> = pricing::every_lookup_key()
        .into_iter()
        .enumerate()
        .map(|(index, key)| (format!("lookup_keys[{index}]"), key))
        .collect();
    let mut params: Vec<(&str, &str)> = names.iter().map(|(name, key)| (name.as_str(), *key)).collect();
    params.push(("limit", "100"));

    let prices = Stripe::new().get("/v1/prices", &params).await?;

    Ok(prices["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|price| {
            Some((
                price["id"].as_str()?.to_owned(),
                price["lookup_key"].as_str()?.to_owned(),
            ))
        })
        .collect())
}
