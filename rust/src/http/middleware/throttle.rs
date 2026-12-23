use laravel::http::{Middleware, Next};
use laravel::prelude::*;
use laravel::rate_limit::{Limit, Quota};

use super::auth::request_signature;
use crate::support::rate_limiter;

const REMAINING: &str = "x-ratelimit-remaining";

/// The framework's `Throttle`, except that a request the cache can't count goes through, as every
/// limiter's does in PHP ([`rate_limiter`]), where the framework answers a `500`. A signed-in user
/// has a count of their own, and a guest their IP address's, unless [`by`](Self::by) names another.
#[derive(Debug, Clone)]
pub struct Throttle {
    limit: Limit,
    bucket: String,
    key: Option<String>,
}

impl Throttle {
    /// Limits equal to each other share each client's count, unless they name a
    /// [`bucket`](Self::bucket).
    #[must_use]
    pub fn per_minute(max: u32) -> Self {
        Self::new(Limit::per_minute(max), format!("{max}/minute"))
    }

    #[must_use]
    pub fn per_hour(max: u32) -> Self {
        Self::new(Limit::per_hour(max), format!("{max}/hour"))
    }

    const fn new(limit: Limit, bucket: String) -> Self {
        Self {
            limit,
            bucket,
            key: None,
        }
    }

    #[must_use]
    pub fn bucket(mut self, bucket: &str) -> Self {
        bucket.clone_into(&mut self.bucket);
        self
    }

    #[must_use]
    pub fn by(mut self, key: String) -> Self {
        self.key = Some(key);
        self
    }
}

impl Middleware for Throttle {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let client = match &self.key {
            Some(key) => key.clone(),
            None => request_signature(&request).await?,
        };
        let quota = rate_limiter::take_slot(&format!("throttle|{}|{client}", self.bucket), self.limit).await?;

        let response = next.run(request).await;

        Ok(match quota {
            Some(quota) => with_quota(response, quota),
            None => response,
        })
    }
}

/// Tells the client what is left, unless an inner throttle already reported less.
fn with_quota(response: Response, quota: Quota) -> Response {
    let reported = response
        .headers()
        .get(REMAINING)
        .and_then(|value| value.to_str().ok()?.parse::<u32>().ok());
    if reported.is_some_and(|reported| reported <= quota.remaining()) {
        return response;
    }

    response
        .with_header("x-ratelimit-limit", quota.limit().to_string())
        .with_header(REMAINING, quota.remaining().to_string())
}
