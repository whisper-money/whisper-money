//! The Stripe price behind a lookup key, which is all the config knows a price by: a read-only
//! `GET /v1/prices`, as `Cashier::stripe()->prices->all(['lookup_keys' => [$key], 'limit' => 1])`.
//!
//! The answer is cached for an hour under `stripe_price_id:{key}` in PHP's `database` store, which
//! PHP's checkout and `email:update` read and write too. The value is stored as PHP serializes it,
//! so either backend reads what the other wrote.

use std::time::Duration;

use crate::services::stripe::Stripe;
use crate::support::cache_store::SerializedValues;

/// `now()->addHour()`.
const CACHED_FOR: Duration = Duration::from_secs(60 * 60);

/// The id of the price `lookup_key` names, or none when Stripe has no such price, as
/// `Cache::remember("stripe_price_id:{$key}", now()->addHour(), ...)`: Stripe is asked only when
/// the cache has no id, and a missing price is cached as PHP's `null`, which reads as a miss.
///
/// # Errors
///
/// Fails when the cache can't be read or written, or when Stripe is asked and fails, as the Stripe
/// SDK throws.
pub async fn price_id(lookup_key: &str) -> laravel::Result<Option<String>> {
    let cache = SerializedValues::database()?;
    let key = format!("stripe_price_id:{lookup_key}");
    if let Some(id) = cache.string(&key).await? {
        return Ok(Some(id));
    }

    let id = fetch_price_id(lookup_key).await?;
    cache.put_string(&key, id.as_deref(), CACHED_FOR).await?;

    Ok(id)
}

/// [`price_id`], failing for a key without a price: charging something else instead is never the
/// right fallback.
///
/// # Errors
///
/// As [`price_id`], and with a 500 when Stripe has no such price.
pub async fn price_id_or_fail(lookup_key: &str) -> laravel::Result<String> {
    price_id(lookup_key).await?.ok_or_else(|| {
        laravel::abort_with(
            500,
            format!("Stripe price not found for lookup key '{lookup_key}'. Run `whisper-money stripe:sync-prices`."),
        )
    })
}

/// `Cashier::stripe()->prices->all(['lookup_keys' => [$key], 'limit' => 1])->data[0]->id ?? null`.
async fn fetch_price_id(lookup_key: &str) -> laravel::Result<Option<String>> {
    let prices = Stripe::new()
        .get("/v1/prices", &[("lookup_keys[0]", lookup_key), ("limit", "1")])
        .await?;

    Ok(prices["data"][0]["id"].as_str().map(str::to_owned))
}
