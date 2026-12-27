//! `Illuminate\Support\Timebox`, which Laravel wraps around what checks a password or a reset
//! token: a refusal takes the same time whatever it was refused for.

use std::time::{Duration, Instant};

use laravel::task;

/// The `auth.timebox_duration` of a config that doesn't set it, as the PHP app's.
const DURATION: Duration = Duration::from_millis(200);

/// Runs `work`, and waits until 200 ms have gone by since it started unless `returns_early` says
/// its result needn't. An error waits too.
///
/// # Errors
///
/// Fails when `work` does.
pub async fn call<T>(
    work: impl Future<Output = laravel::Result<T>>,
    returns_early: impl FnOnce(&T) -> bool,
) -> laravel::Result<T> {
    let started = Instant::now();
    let result = work.await;

    if !result.as_ref().is_ok_and(returns_early) {
        task::sleep(DURATION.saturating_sub(started.elapsed())).await;
    }

    result
}
