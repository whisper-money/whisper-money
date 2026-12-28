//! The Stripe price behind a lookup key, which is all the config knows a price by: a read-only call
//! to `/v1/prices`.
//!
//! The answer is cached for an hour under `stripe_price_id:{key}` in the `database` store, as a
//! PHP-serialized value ([`SerializedValues`]).

use std::time::Duration;

use crate::services::stripe::Stripe;
use crate::support::cache_store::SerializedValues;

const CACHED_FOR: Duration = Duration::from_secs(60 * 60);

/// The id of the price `lookup_key` names, or none when Stripe has no such price. Stripe is asked
/// only when the cache has no id, and a missing price is cached as a `null`, which reads as a miss.
///
/// # Errors
///
/// Fails when the cache can't be read or written, or when Stripe is asked and fails.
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

async fn fetch_price_id(lookup_key: &str) -> laravel::Result<Option<String>> {
    let prices = Stripe::new()
        .get("/v1/prices", &[("lookup_keys[0]", lookup_key), ("limit", "1")])
        .await?;

    Ok(prices["data"][0]["id"].as_str().map(str::to_owned))
}
