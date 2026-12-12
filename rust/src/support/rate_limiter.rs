//! `Illuminate\Cache\RateLimiter`'s fixed window: a counter that lives `decay` from its first hit,
//! next to a `:timer` key holding when the window ends. The framework's limiter refills a token
//! bucket instead, so its budget and `Retry-After` drift from PHP's.

use std::time::Duration;

use laravel::cache;

/// What a hit on the limiter decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Counted, with the attempts left in the window.
    Allowed { remaining: u64 },
    /// Over the limit: refused without counting, until the window ends in `retry_after` seconds.
    Throttled { retry_after: u64, reset_at: i64 },
}

/// `tooManyAttempts()` then `hit()`, as `ThrottleRequests` runs them.
///
/// # Errors
///
/// Fails when the cache can't be read or written.
pub async fn attempt(key: &str, max_attempts: u64, decay: Duration) -> laravel::Result<Hit> {
    let timer = format!("{key}:timer");
    let now = laravel::now().timestamp().as_second();

    if attempts(key).await? >= max_attempts {
        if let Some(available_at) = cache::get::<i64>(&timer).await.ok().flatten() {
            let retry_after = u64::try_from(available_at - now).unwrap_or(0);

            return Ok(Hit::Throttled {
                retry_after,
                reset_at: now + i64::try_from(retry_after).unwrap_or(0),
            });
        }

        cache::forget(key).await?;
    }

    let available_at = now + i64::try_from(decay.as_secs()).unwrap_or(i64::MAX);
    cache::add(&timer, available_at, decay).await?;
    let added = cache::add(key, 0_u64, decay).await?;
    let hits = cache::increment(key, 1).await?.unwrap_or(1);
    if !added && hits == 1 {
        cache::put(key, 1_u64, decay).await?;
    }

    Ok(Hit::Allowed {
        remaining: max_attempts.saturating_sub(u64::try_from(hits).unwrap_or(0)),
    })
}

async fn attempts(key: &str) -> laravel::Result<u64> {
    Ok(cache::get::<u64>(key).await.ok().flatten().unwrap_or(0))
}
