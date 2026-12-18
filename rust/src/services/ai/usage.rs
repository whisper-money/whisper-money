//! The tokens the providers report billing, as `ai:categorization-eval` listens for them: laravel/ai's
//! `AgentPrompted` (Gemini's usage, read from each answer) and the HTTP client's `ResponseReceived`
//! for Jev (every response, a rate-limited retry included).
//!
//! The count is kept per task, so only the work [`measure`] wraps is counted, and two evaluations
//! running at once (or a test beside another) never add to each other's.

use std::cell::Cell;
use std::future::Future;

tokio::task_local! {
    static METER: Cell<Tokens>;
}

/// Tokens billed, input and output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: i64,
    pub output: i64,
}

/// Runs `work`, counting the tokens the providers report while it runs.
pub async fn measure<F: Future>(work: F) -> (F::Output, Tokens) {
    METER
        .scope(Cell::new(Tokens::default()), async {
            let output = work.await;
            (output, METER.with(Cell::get))
        })
        .await
}

/// Adds a response's tokens to the count, when something is measuring.
pub fn record(input: i64, output: i64) {
    let _ = METER.try_with(|meter| {
        let tokens = meter.get();
        meter.set(Tokens {
            input: tokens.input + input,
            output: tokens.output + output,
        });
    });
}
