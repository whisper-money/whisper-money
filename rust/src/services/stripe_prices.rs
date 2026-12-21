//! The Stripe price behind a lookup key, which is all the config knows a price by: a read-only
//! `GET /v1/prices`, as `Cashier::stripe()->prices->all(['lookup_keys' => [$key], 'limit' => 1])`.
//!
//! The answer is cached for an hour under `stripe_price_id:{key}` in PHP's `database` store, which
//! PHP's checkout and `email:update` read and write too. The value is stored as PHP serializes it,
//! so either backend reads what the other wrote.

use std::time::Duration;

use laravel::config::Section;
use laravel::http::client;
use serde_json::Value;

use crate::support::php_cache::PhpValues;

/// `cashier.secret`, and where Stripe's API is: `STRIPE_API_BASE` points the Rust app at a
/// stand-in, which PHP sets in code (`Cashier::$apiBaseUrl`) instead.
#[derive(Clone, Debug, Section)]
pub struct Stripe {
    #[env("STRIPE_SECRET")]
    pub secret: Option<String>,
    #[env("STRIPE_API_BASE", default = "https://api.stripe.com".to_owned())]
    pub api_base: String,
}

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
    let cache = PhpValues::database()?;
    let key = format!("stripe_price_id:{lookup_key}");
    if let Some(id) = cache.string(&key).await? {
        return Ok(Some(id));
    }

    let id = fetch_price_id(lookup_key).await?;
    cache.put_string(&key, id.as_deref(), CACHED_FOR).await?;

    Ok(id)
}

/// `Cashier::stripe()->prices->all(['lookup_keys' => [$key], 'limit' => 1])->data[0]->id ?? null`.
async fn fetch_price_id(lookup_key: &str) -> laravel::Result<Option<String>> {
    let config = laravel::config().section::<Stripe>().clone();
    let Some(secret) = config.secret.filter(|secret| !secret.is_empty()) else {
        return Err(laravel::Error::msg(
            "No API key provided. Set your API key when constructing the StripeClient instance, or provide it on a per-request basis using the `api_key` key in the $opts argument.",
        ));
    };

    let response = client::get(format!("{}/v1/prices", config.api_base.trim_end_matches('/')))
        .token(secret)
        .query([("lookup_keys[0]", lookup_key), ("limit", "1")])
        .send()
        .await?;
    let body: Value = response.json().unwrap_or(Value::Null);
    if response.failed() {
        let message = body["error"]["message"]
            .as_str()
            .unwrap_or("Stripe refused the request.");
        return Err(laravel::Error::msg(message.to_owned()));
    }

    Ok(body["data"][0]["id"].as_str().map(str::to_owned))
}
