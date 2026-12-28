//! The job middleware and unique-job locks the PHP app's jobs use, with PHP's lock keys and
//! defaults: `RateLimited` ([`RateLimited`]), `WithoutOverlapping` ([`WithoutOverlapping`]) and
//! `ShouldBeUnique` ([`dispatch_unique`], [`ReleaseUniqueLock`], [`release_unique_lock`]).
//!
//! The locks live in the default cache store, which must be one every worker shares
//! (`CACHE_STORE=database`, the PHP tables: [`crate::support::cache_store`]).

use std::fmt::Display;
use std::time::Duration;

use laravel::cache;
use laravel::queue::{self, Attempt, Job, JobId, Middleware, Next, PendingDispatch};
use laravel::rate_limit::Limit;

use crate::parity::PortOf;
use crate::support::rate_limiter;

/// How long a lock taken without a lifetime lasts: `DatabaseLock`'s `defaultTimeoutInSeconds`.
const DEFAULT_LOCK_LIFETIME: Duration = Duration::from_secs(86_400);

/// The limiters `AppServiceProvider` defines for jobs, by name.
fn limiter(name: &str) -> Option<Limit> {
    match name {
        // SES allows 10 sends a second; every mailable and job on the `emails` queue shares it.
        "emails" => Some(Limit::per_second(10)),
        _ => None,
    }
}

/// `Illuminate\Queue\Middleware\RateLimited`: a job over its limiter's limit goes back on the queue
/// after `release_after` (or straight away), which spends one of its tries, as in PHP.
#[derive(Debug, Clone)]
pub struct RateLimited {
    limiter: &'static str,
    release_after: Duration,
}

impl RateLimited {
    #[must_use]
    pub const fn new(limiter: &'static str) -> Self {
        Self {
            limiter,
            release_after: Duration::ZERO,
        }
    }

    #[must_use]
    pub const fn release_after(mut self, delay: Duration) -> Self {
        self.release_after = delay;
        self
    }
}

/// `(new RateLimited('emails'))->releaseAfter(1)`, which every mailable and job on the `emails`
/// queue declares.
#[must_use]
pub const fn rate_limited_emails() -> RateLimited {
    RateLimited::new("emails").release_after(Duration::from_secs(1))
}

impl Middleware for RateLimited {
    async fn handle(self, attempt: &Attempt, next: Next) -> laravel::Result<()> {
        let Some(limit) = limiter(self.limiter) else {
            return next.run().await;
        };

        if rate_limiter::take_slot(self.limiter, limit).await.is_err() {
            attempt.release(self.release_after);
            return Ok(());
        }

        next.run().await
    }
}

/// `Illuminate\Queue\Middleware\WithoutOverlapping`: one run per key at a time. A run that finds the
/// key locked goes back on the queue after `release_after`, or, without it, ends as done.
#[derive(Debug, Clone)]
pub struct WithoutOverlapping {
    lock: String,
    release_after: Option<Duration>,
    expire_after: Duration,
}

impl WithoutOverlapping {
    /// Locks `key` for the job `J`, under PHP's key (`laravel-queue-overlap:<class>:<key>`).
    #[must_use]
    pub fn new<J: PortOf>(key: impl Display) -> Self {
        Self {
            lock: format!("laravel-queue-overlap:{}:{key}", J::STORED_CLASS),
            release_after: None,
            expire_after: DEFAULT_LOCK_LIFETIME,
        }
    }

    #[must_use]
    pub const fn release_after(mut self, delay: Duration) -> Self {
        self.release_after = Some(delay);
        self
    }

    /// How long the lock outlives a worker that died holding it. Zero is PHP's default, a day.
    #[must_use]
    pub const fn expire_after(mut self, lifetime: Duration) -> Self {
        self.expire_after = if lifetime.is_zero() {
            DEFAULT_LOCK_LIFETIME
        } else {
            lifetime
        };
        self
    }
}

impl Middleware for WithoutOverlapping {
    async fn handle(self, attempt: &Attempt, next: Next) -> laravel::Result<()> {
        let lock = cache::lock(&self.lock, self.expire_after)?;
        if !lock.acquire().await? {
            if let Some(delay) = self.release_after {
                attempt.release(delay);
            }
            return Ok(());
        }

        let result = next.run().await;
        // The run's own outcome wins: a lock that can't be freed expires after `expire_after`.
        if let Err(error) = lock.release().await {
            tracing::warn!(%error, lock = %self.lock, "a job's overlap lock couldn't be released");
        }

        result
    }
}

/// The lock `ShouldBeUnique` takes for a job of class `J` with this `uniqueId`.
#[must_use]
pub fn unique_lock_key<J: PortOf>(unique_id: impl Display) -> String {
    format!("laravel_unique_job:{}:{unique_id}", J::STORED_CLASS)
}

/// Dispatches a `ShouldBeUnique` job unless one with the same `unique_id` is still queued or running,
/// as PHP's `PendingDispatch` does: returns `None` for a job it left out. `unique_for` is `$uniqueFor`
/// (zero: until the job ends, or a day at most).
///
/// The job releases the lock when it ends: [`ReleaseUniqueLock`] in its middleware, and
/// [`release_unique_lock`] in its `failed` hook.
///
/// # Errors
///
/// Fails when the lock can't be read or the job can't be queued; the lock is released then.
pub async fn dispatch_unique<J: Job + PortOf>(
    job: J,
    unique_id: impl Display,
    unique_for: Duration,
) -> laravel::Result<Option<JobId>> {
    dispatch_unique_pending(queue::dispatch(job), unique_id, unique_for).await
}

/// [`dispatch_unique`] for a dispatch already pointed somewhere, such as a queue named by the config
/// (`viaQueue()`).
///
/// # Errors
///
/// As [`dispatch_unique`].
pub async fn dispatch_unique_pending<J: Job + PortOf>(
    dispatch: PendingDispatch<J>,
    unique_id: impl Display,
    unique_for: Duration,
) -> laravel::Result<Option<JobId>> {
    let lifetime = if unique_for.is_zero() {
        DEFAULT_LOCK_LIFETIME
    } else {
        unique_for
    };
    let lock = cache::lock(&unique_lock_key::<J>(unique_id), lifetime)?;
    if !lock.acquire().await? {
        return Ok(None);
    }

    match dispatch.await {
        Err(error) => {
            lock.force_release().await?;
            Err(error)
        }
        dispatched => dispatched,
    }
}

/// Frees a unique job's lock, as `UniqueLock::release` does once the job ends.
///
/// # Errors
///
/// Fails when the cache store can't be written.
pub async fn release_unique_lock<J: PortOf>(unique_id: impl Display) -> laravel::Result<()> {
    cache::lock(&unique_lock_key::<J>(unique_id), DEFAULT_LOCK_LIFETIME)?
        .force_release()
        .await
}

/// Frees a unique job's lock once a run of it succeeds, as `CallQueuedHandler` does. A failed run
/// keeps it for the retry; the job's `failed` hook frees it with [`release_unique_lock`]. A job that
/// releases itself back onto the queue frees the lock itself on the runs that end it, rather than
/// using this middleware, which can't tell a release from a success.
#[derive(Debug, Clone)]
pub struct ReleaseUniqueLock {
    lock: String,
}

impl ReleaseUniqueLock {
    #[must_use]
    pub fn new<J: PortOf>(unique_id: impl Display) -> Self {
        Self {
            lock: unique_lock_key::<J>(unique_id),
        }
    }
}

impl Middleware for ReleaseUniqueLock {
    async fn handle(self, _attempt: &Attempt, next: Next) -> laravel::Result<()> {
        next.run().await?;

        cache::lock(&self.lock, DEFAULT_LOCK_LIFETIME)?.force_release().await
    }
}
