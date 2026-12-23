//! `Illuminate\Cache\RateLimiter`'s fixed window: a counter that lives `decay` from its first hit,
//! next to a `:timer` key holding when the window ends. The framework's limiter refills a token
//! bucket instead, so its budget and `Retry-After` drift from PHP's.
//!
//! PHP keeps it in the `failover` store (`cache.limiter`), which turns to the memory of the request
//! when the database fails. Here a hit the cache can't count is let through and logged, which
//! comes to the same: concurrent requests that deadlock are answered instead of failing. The
//! framework's own `failover` store isn't used because it would skip the database for ten seconds
//! after each failure, and every limit with it.

use std::time::Duration;

use laravel::cache;
use laravel::rate_limit::{self, Limit, Quota, TooManyAttempts};

/// What a hit on the limiter decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Counted, with the attempts left in the window.
    Allowed { remaining: u64 },
    /// Over the limit: refused without counting, until the window ends in `retry_after` seconds.
    Throttled { retry_after: u64, reset_at: i64 },
}

/// `tooManyAttempts()` then `hit()`, as `ThrottleRequests` runs them. A hit the cache fails to
/// count is allowed.
pub async fn attempt(key: &str, max_attempts: u64, decay: Duration) -> Hit {
    let timer = format!("{key}:timer");
    let now = laravel::now().timestamp().as_second();
    let made = attempts(key).await;

    if made >= max_attempts
        && let Some(available_at) = cache::get::<i64>(&timer).await.ok().flatten()
    {
        let retry_after = u64::try_from(available_at - now).unwrap_or(0);

        return Hit::Throttled {
            retry_after,
            reset_at: now + i64::try_from(retry_after).unwrap_or(0),
        };
    }

    let hits = match hit(key, &timer, made >= max_attempts, now, decay).await {
        Ok(hits) => hits,
        Err(error) => {
            log_failover(&error);
            made
        }
    };

    Hit::Allowed {
        remaining: max_attempts.saturating_sub(hits),
    }
}

/// Counts a hit, from zero when the window of the last ones is over, and returns how many there are.
async fn hit(key: &str, timer: &str, window_over: bool, now: i64, decay: Duration) -> laravel::Result<u64> {
    if window_over {
        cache::forget(key).await?;
    }

    let available_at = now + i64::try_from(decay.as_secs()).unwrap_or(i64::MAX);
    cache::add(timer, available_at, decay).await?;
    let added = cache::add(key, 0_u64, decay).await?;
    let hits = cache::increment(key, 1).await?.unwrap_or(1);
    if !added && hits == 1 {
        cache::put(key, 1_u64, decay).await?;
    }

    Ok(u64::try_from(hits).unwrap_or(0))
}

async fn attempts(key: &str) -> u64 {
    cache::get::<u64>(key).await.ok().flatten().unwrap_or(0)
}

/// Counts an attempt at `key` in the framework's limiter, and returns what is left: nothing known
/// when the cache fails to count it, which allows it.
///
/// # Errors
///
/// [`TooManyAttempts`] when it is over the limit.
pub async fn take_slot(key: &str, limit: Limit) -> Result<Option<Quota>, TooManyAttempts> {
    match rate_limit::attempt(key, limit).await {
        Ok(taken) => taken.map(Some),
        Err(error) => {
            log_failover(&error);
            Ok(None)
        }
    }
}

/// Without this line, a store that keeps failing would go unnoticed.
// @parity listener:App\Listeners\LogCacheFailover@handle
fn log_failover(error: &laravel::Error) {
    tracing::warn!(store = "database", %error, "Cache store failed over");
}
