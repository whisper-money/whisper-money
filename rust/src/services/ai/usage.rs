//! The tokens the providers report billing, as `ai:categorization-eval` listens for them: laravel/ai's
//! `AgentPrompted` (the model's usage, read from each answer) and the HTTP client's `ResponseReceived`
//! for Jev (every response, a rate-limited retry included).
//!
//! The count is kept per task, so only the work [`measure`] wraps is counted, and two evaluations
//! running at once (or a test beside another) never add to each other's. A task the measured work
//! spawns is outside the count: the providers are called on the measured task itself.

use std::cell::Cell;
use std::future::Future;

use serde_json::Value;

use crate::support::php_value;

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

/// Whether something is measuring: a response needn't be read for its tokens otherwise.
#[must_use]
pub fn measuring() -> bool {
    METER.try_with(|_| ()).is_ok()
}

/// laravel/ai's `extractUsage()` of a Gemini answer's `usage`: thinking tokens are reported apart
/// from the output they're billed with.
pub fn record_gemini(usage: &Value) {
    record(
        count(usage, "total_input_tokens"),
        count(usage, "total_output_tokens") + count(usage, "total_thought_tokens"),
    );
}

/// laravel/ai's Ollama `extractUsage()`: the prompt's and the answer's evaluated tokens.
pub fn record_ollama(data: &Value) {
    record(count(data, "prompt_eval_count"), count(data, "eval_count"));
}

/// laravel/ai's OpenAI-compatible `extractUsage()` of a chat completion's `usage`.
pub fn record_openai_compatible(usage: &Value) {
    record(count(usage, "prompt_tokens"), count(usage, "completion_tokens"));
}

/// A Jev response's `usage`.
pub fn record_jev(response: &Value) {
    let usage = &response["usage"];
    record(count(usage, "input_tokens"), count(usage, "output_tokens"));
}

fn count(usage: &Value, key: &str) -> i64 {
    usage.get(key).map_or(0, php_value::int)
}

/// Adds tokens to the count, when something is measuring.
fn record(input: i64, output: i64) {
    let _ = METER.try_with(|meter| {
        let tokens = meter.get();
        meter.set(Tokens {
            input: tokens.input + input,
            output: tokens.output + output,
        });
    });
}
