//! The Stripe price behind a lookup key, which is all the config knows a price by: a read-only
//! `GET /v1/prices`, cached for an hour under `stripe_price_id:{key}` as PHP's `StripePriceIds`
//! and `email:update` cache it. The two backends don't share the cached value (PHP stores it
//! `serialize()`d), so each asks Stripe once an hour.

use laravel::cache;
use laravel::config::Section;
use laravel::http::client;
use laravel::time::ToSpan;
use serde_json::Value;

/// `cashier.secret`, and where Stripe's API is: `STRIPE_API_BASE` points the Rust app at a
/// stand-in, which PHP sets in code (`Cashier::$apiBaseUrl`) instead.
#[derive(Clone, Debug, Section)]
pub struct Stripe {
    #[env("STRIPE_SECRET")]
    pub secret: Option<String>,
    #[env("STRIPE_API_BASE", default = "https://api.stripe.com".to_owned())]
    pub api_base: String,
}

/// The id of the price `lookup_key` names, or none when Stripe has no such price.
///
/// # Errors
///
/// Fails without a secret key, when Stripe can't be reached or refuses the request, as the Stripe
/// SDK throws.
pub async fn price_id(lookup_key: &str) -> laravel::Result<Option<String>> {
    let cache_key = format!("stripe_price_id:{lookup_key}");
    if let Some(id) = cache::get::<String>(&cache_key).await? {
        return Ok(Some(id));
    }

    let id = fetch(lookup_key).await?;
    if let Some(id) = &id {
        cache::put(&cache_key, id, 1.hours()).await?;
    }

    Ok(id)
}

async fn fetch(lookup_key: &str) -> laravel::Result<Option<String>> {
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
