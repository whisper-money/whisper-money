//! `Illuminate\Support\Sleep`: a pause a test can skip. `laravel-rust` has no fake for
//! [`laravel::task::sleep`], and a provider polled every few seconds would hold a test (or a
//! cross-check replaying hundreds of runs) for as long.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::time::ToSpan;

/// How many fakes are alive: while any is, pauses return at once.
static FAKES: AtomicUsize = AtomicUsize::new(0);

/// `Sleep::for($seconds)->seconds()`.
pub async fn seconds(seconds: i64) {
    if FAKES.load(Ordering::SeqCst) > 0 {
        return;
    }
    laravel::task::sleep(seconds.seconds()).await;
}

/// `Sleep::fake()`, until the guard drops. Process-wide, as tests sharing a binary run together:
/// one that wants a real pause must not run beside one that fakes it.
#[must_use]
pub fn fake() -> Fake {
    FAKES.fetch_add(1, Ordering::SeqCst);
    Fake
}

pub struct Fake;

impl Drop for Fake {
    fn drop(&mut self) {
        FAKES.fetch_sub(1, Ordering::SeqCst);
    }
}
