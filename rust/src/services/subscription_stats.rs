//! `App\Services\Stripe\SubscriptionStatsCollector`: how many subscriptions Stripe has active and on
//! trial, and what they bring in a month, by currency.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::services::stripe::{Stripe, StripeError};

/// The subscriptions of one status in one currency.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bucket {
    pub count: u64,
    /// The monthly recurring revenue, in major units (euros, not cents).
    pub mrr: f64,
}

/// What `collect()` returns, by lowercase currency code.
#[derive(Debug, Default)]
pub struct Stats {
    pub active: BTreeMap<String, Bucket>,
    pub trialing: BTreeMap<String, Bucket>,
}

impl Stats {
    /// Every currency with a subscription, in order, with its active and its trialing ones.
    #[must_use]
    pub fn by_currency(&self) -> BTreeMap<&str, (Bucket, Bucket)> {
        let mut currencies: BTreeMap<&str, (Bucket, Bucket)> = BTreeMap::new();
        for (currency, bucket) in &self.active {
            currencies.entry(currency).or_default().0 = *bucket;
        }
        for (currency, bucket) in &self.trialing {
            currencies.entry(currency).or_default().1 = *bucket;
        }

        currencies
    }
}

/// `collect()`.
///
/// # Errors
///
/// Fails when Stripe can't be asked or refuses.
pub async fn collect() -> Result<Stats, StripeError> {
    let stripe = Stripe::new();

    Ok(Stats {
        active: collect_status(&stripe, "active").await?,
        trialing: collect_status(&stripe, "trialing").await?,
    })
}

async fn collect_status(stripe: &Stripe, status: &str) -> Result<BTreeMap<String, Bucket>, StripeError> {
    let mut buckets: BTreeMap<String, Bucket> = BTreeMap::new();
    let mut last_seen: Option<String> = None;
    loop {
        let mut params = vec![
            ("status", status),
            ("limit", "100"),
            ("expand[0]", "data.items.data.price"),
        ];
        if let Some(id) = &last_seen {
            params.push(("starting_after", id));
        }
        let page = stripe.get("/v1/subscriptions", &params).await?;
        let subscriptions = page["data"].as_array().map(Vec::as_slice).unwrap_or_default();
        for subscription in subscriptions {
            let currency = subscription["currency"].as_str().unwrap_or_default().to_lowercase();
            let bucket = buckets.entry(currency).or_default();
            bucket.count += 1;
            bucket.mrr += monthly_value(subscription);
        }

        last_seen = subscriptions
            .last()
            .and_then(|subscription| subscription["id"].as_str())
            .map(str::to_owned);
        if page["has_more"] != true || last_seen.is_none() {
            return Ok(buckets);
        }
    }
}

/// What a subscription is worth a month, in major units, its yearly or weekly prices spread.
fn monthly_value(subscription: &Value) -> f64 {
    subscription["items"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| !item["price"]["recurring"].is_null())
        .map(|item| {
            let recurring = &item["price"]["recurring"];
            let amount = item["price"]["unit_amount"].as_f64().unwrap_or(0.0) / 100.0;
            let quantity = item["quantity"].as_f64().unwrap_or(1.0);
            let interval_count = recurring["interval_count"]
                .as_f64()
                .filter(|count| *count != 0.0)
                .unwrap_or(1.0);
            let per_month = match recurring["interval"].as_str() {
                Some("day") => amount * 365.0 / 12.0,
                Some("week") => amount * 52.0 / 12.0,
                Some("month") => amount,
                Some("year") => amount / 12.0,
                _ => 0.0,
            };

            per_month / interval_count * quantity
        })
        .sum()
}
