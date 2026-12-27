use std::time::Duration;

use laravel::http::{Middleware, Next};
use laravel::prelude::*;
use md5::Md5;
use sha1::{Digest, Sha1};

use crate::http::api_v1::TOO_MANY_ATTEMPTS;
use crate::http::current_user;
use crate::support::rate_limiter::{self, Hit};

const REMAINING: &str = "x-ratelimit-remaining";

/// Laravel's `throttle` middleware (`ThrottleRequests`), counting in PHP's fixed window under PHP's
/// keys. The framework's own refills a token bucket, and answers a `500` when the cache fails, where
/// this lets the request through ([`rate_limiter`]).
///
/// Without a [`name`](Self::named) it is a `throttle:<max>,<minutes>`: as in PHP, all of those add to
/// one count for each signed-in user, or each IP address for a guest, whatever the route and the
/// maximum. A named one has a count of its own for each key.
// @parity middleware:alias:throttle
#[derive(Debug, Clone)]
pub struct Throttle {
    max: u32,
    decay: Duration,
    key: Option<String>,
}

impl Throttle {
    #[must_use]
    pub const fn per_minute(max: u32) -> Self {
        Self::new(max, 60)
    }

    #[must_use]
    pub const fn per_hour(max: u32) -> Self {
        Self::new(max, 3600)
    }

    const fn new(max: u32, seconds: u64) -> Self {
        Self {
            max,
            decay: Duration::from_secs(seconds),
            key: None,
        }
    }

    /// `RateLimiter::for($name, …->by($key))`.
    #[must_use]
    pub fn named(mut self, name: &str, key: &str) -> Self {
        self.key = Some(hex::encode(Md5::digest(format!("{name}{key}"))));
        self
    }

    /// Counts the request: what is left of the limit, or how long until it can be made again.
    pub async fn attempt(&self, request: &Request) -> laravel::Result<Hit> {
        let key = match &self.key {
            Some(key) => key.clone(),
            None => request_signature(request).await?,
        };

        Ok(rate_limiter::attempt(&key, u64::from(self.max), self.decay).await)
    }

    /// Tells the client what is left, unless an inner throttle already reported less.
    pub fn report(&self, response: Response, remaining: u64) -> Response {
        let reported = response
            .headers()
            .get(REMAINING)
            .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
        if reported.is_some_and(|reported| reported <= remaining) {
            return response;
        }

        response
            .with_header("x-ratelimit-limit", self.max.to_string())
            .with_header(REMAINING, remaining.to_string())
    }
}

impl Middleware for Throttle {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        match self.attempt(&request).await? {
            Hit::Allowed { remaining } => Ok(self.report(next.run(request).await, remaining)),
            Hit::Throttled { retry_after, reset_at } => {
                Err(laravel::abort_with(StatusCode::TOO_MANY_REQUESTS, TOO_MANY_ATTEMPTS)
                    .with_header("x-ratelimit-limit", self.max.to_string())
                    .with_header(REMAINING, "0")
                    .with_header("retry-after", retry_after.to_string())
                    .with_header("x-ratelimit-reset", reset_at.to_string()))
            }
        }
    }
}

/// Who an unnamed limit counts for (`resolveRequestSignature`): the signed-in user, or the IP address
/// of a guest, after the domain no route has.
async fn request_signature(request: &Request) -> laravel::Result<String> {
    let client = match current_user(request).await? {
        Some(user) => user.id.to_string(),
        None => format!("|{}", request.ip()),
    };

    Ok(hex::encode(Sha1::digest(client)))
}
