//! The model client: what `$agent->prompt($text, provider: …, model: …)` sends through laravel/ai,
//! for the agents the app defines (instructions, one user message and, for structured output, a
//! JSON schema).
//!
//! laravel/ai has no Rust equivalent, so this is a thin hand-written client over
//! `laravel::http::client` (which tests fake) rather than an SDK, for the drivers the app's
//! `*_PROVIDER` variables can name: Gemini's Interactions API (the default), Ollama's chat API and an
//! OpenAI-compatible Chat Completions endpoint ([`drivers`]). The body is the bytes PHP's
//! `json_encode` writes, the timeout is the agent's (laravel/ai's default, 60 seconds, unless the
//! caller gives one), and a rate-limited or overloaded answer that names a `Retry-After` of ten
//! seconds or less is tried once more after it, as `HandlesFailoverErrors::withErrorHandling` does.
//!
//! Partial: laravel/ai's other drivers (OpenAI's Responses API, Anthropic, …) fail with
//! [`AiError::UnsupportedProvider`] instead of reaching them.

mod drivers;

use std::fmt;
use std::sync::LazyLock;

use laravel::http::client::{self, Error as HttpError, Response};
use laravel::time::ToSpan;
use regex::Regex;
use serde_json::{Map, Value};

use self::drivers::{Driver, Outbound};
use super::usage;

/// laravel/ai's timeout for an agent that doesn't declare one.
pub const DEFAULT_TIMEOUT_SECONDS: i64 = 60;

/// The longest `Retry-After` laravel/ai waits out in place.
const MAX_RETRY_AFTER_SECONDS: i64 = 10;

/// The statuses laravel/ai reads as a provider that is transiently down.
const OVERLOADED_STATUSES: [u16; 6] = [502, 503, 504, 520, 522, 524];

/// The error codes or types that make a 429 a spent quota rather than a rate limit.
const INSUFFICIENT_CREDIT_CODES: [&str; 5] = [
    "insufficient_quota",
    "credit_balance_exhausted",
    "organization_spend_limit_exceeded",
    "project_spend_limit_exceeded",
    "organization_usage_limit_exceeded",
];

/// One prompt to an agent.
#[derive(Clone, Debug)]
pub struct Prompt<'a> {
    /// The agent's `instructions()`, its system prompt.
    pub instructions: &'a str,
    /// The agent's `schema()` as laravel/ai's `ObjectSchema` writes it, for structured output.
    pub schema: Option<&'a Value>,
    /// The user message.
    pub text: &'a str,
    /// A laravel/ai provider name (`Lab`), such as `gemini`.
    pub provider: &'a str,
    pub model: &'a str,
    pub timeout_seconds: i64,
}

/// What the model answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// The text of every `model_output` step, joined.
    pub text: String,
    /// The text decoded as JSON, for a structured prompt: an empty map when it doesn't decode to an
    /// array or object, as laravel/ai's `decodeStructuredOutput()` gives.
    pub structured: Map<String, Value>,
}

/// Why a prompt got no answer: laravel/ai's exceptions, each naming the provider as they do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    /// The provider couldn't be reached (DNS, connect, timeout): `ProviderConnectionException`.
    Connection { provider: String, cause: String },
    /// 429: `RateLimitedException`.
    RateLimited { provider: String },
    /// 502, 503, 504, 520, 522 or 524: `ProviderOverloadedException`.
    Overloaded { provider: String, status: u16 },
    /// 402, or a 429 for a spent quota: `InsufficientCreditsException`.
    InsufficientCredits { provider: String },
    /// `InvalidApiKeyException`, with the response's status and Guzzle's summary of its body.
    InvalidApiKey {
        provider: String,
        status: u16,
        summary: Option<String>,
    },
    /// Any other error status: the `RequestException` itself, with Guzzle's summary of the body.
    Request { status: u16, summary: Option<String> },
    /// A 2xx whose body is an error (or, from Gemini, a failed interaction): `AiException`, its
    /// message whole.
    Response(String),
    /// A provider configured wrong, such as an OpenAI-compatible one without a URL:
    /// `InvalidArgumentException`.
    InvalidArgument(String),
    /// A provider this client doesn't speak.
    UnsupportedProvider(String),
}

impl AiError {
    /// Whether laravel/ai would fail over to another provider: `FailoverableException`. The app
    /// treats these as transient, where any other error is a bug to report.
    #[must_use]
    pub const fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Connection { .. }
                | Self::RateLimited { .. }
                | Self::Overloaded { .. }
                | Self::InsufficientCredits { .. }
        )
    }

    /// The class of the exception PHP throws for it, as `$exception::class` names it.
    #[must_use]
    pub const fn stored_class(&self) -> &'static str {
        match self {
            Self::Connection { .. } => "Laravel\\Ai\\Exceptions\\ProviderConnectionException",
            Self::RateLimited { .. } => "Laravel\\Ai\\Exceptions\\RateLimitedException",
            Self::Overloaded { .. } => "Laravel\\Ai\\Exceptions\\ProviderOverloadedException",
            Self::InsufficientCredits { .. } => "Laravel\\Ai\\Exceptions\\InsufficientCreditsException",
            Self::InvalidApiKey { .. } => "Laravel\\Ai\\Exceptions\\InvalidApiKeyException",
            Self::Request { .. } => "Illuminate\\Http\\Client\\RequestException",
            Self::Response(_) => "Laravel\\Ai\\Exceptions\\AiException",
            Self::InvalidArgument(_) | Self::UnsupportedProvider(_) => "InvalidArgumentException",
        }
    }
}

/// laravel/ai's messages, word for word: the suggestions store them on a failed run.
impl fmt::Display for AiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connection { provider, .. } => write!(formatter, "Could not connect to AI provider [{provider}]."),
            Self::RateLimited { provider } => {
                write!(formatter, "Application rate limited by AI provider [{provider}].")
            }
            Self::Overloaded { provider, .. } => write!(formatter, "AI provider [{provider}] is overloaded."),
            Self::InsufficientCredits { provider } => {
                write!(formatter, "AI provider [{provider}] has insufficient credits or quota.")
            }
            Self::InvalidApiKey {
                provider,
                status,
                summary,
            } => write!(
                formatter,
                "Missing or invalid API key for AI provider [{provider}]. {}",
                RequestFailure(*status, summary.as_deref())
            ),
            Self::Request { status, summary } => RequestFailure(*status, summary.as_deref()).fmt(formatter),
            Self::Response(message) | Self::InvalidArgument(message) => formatter.write_str(message),
            Self::UnsupportedProvider(provider) => {
                write!(formatter, "AI provider `{provider}` has no Rust client yet")
            }
        }
    }
}

impl std::error::Error for AiError {}

/// Whether `error` is an [`AiError`] laravel/ai would fail over on: a provider down, busy or out of
/// quota, which the app waits out rather than reports.
#[must_use]
pub fn is_transient(error: &laravel::Error) -> bool {
    error.downcast_ref::<AiError>().is_some_and(AiError::is_transient)
}

/// `RequestException::prepareMessage()`.
struct RequestFailure<'a>(u16, Option<&'a str>);

impl fmt::Display for RequestFailure<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "HTTP request returned status code {}", self.0)?;
        match self.1 {
            Some(summary) => write!(formatter, ":\n{summary}\n"),
            None => Ok(()),
        }
    }
}

/// How many bytes of a failed response's body its exception quotes (`RequestException::$truncateAt`).
const SUMMARY_BYTES: usize = 120;

static NOT_PRINTABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}\p{P}\p{S}\p{Z}\n\r\t]").expect("a pattern"));

/// Guzzle's `Message::bodySummary()`: the body's first bytes, with a character cut in half dropped
/// and `(truncated...)` marked; none for an empty body, or one with bytes that aren't printable
/// UTF-8.
fn body_summary(body: &[u8]) -> Option<String> {
    if body.is_empty() {
        return None;
    }
    let summary = if body.len() > SUMMARY_BYTES {
        let head = &body[..SUMMARY_BYTES];
        let head = match std::str::from_utf8(head) {
            Ok(_) => head,
            Err(error) if error.error_len().is_none() => &head[..error.valid_up_to()],
            Err(_) => head,
        };
        let mut summary = String::from_utf8(head.to_vec()).ok()?;
        summary.push_str(" (truncated...)");
        summary
    } else {
        String::from_utf8(body.to_vec()).ok()?
    };

    (!NOT_PRINTABLE.is_match(&summary)).then_some(summary)
}

/// Sends `prompt` and reads the answer.
///
/// # Errors
///
/// Fails with an [`AiError`] (inside the `laravel::Error`) when the provider can't be reached,
/// refuses the request or answers with an error.
pub async fn send(prompt: &Prompt<'_>) -> laravel::Result<Answer> {
    let driver =
        Driver::named(prompt.provider).ok_or_else(|| AiError::UnsupportedProvider(prompt.provider.to_owned()))?;
    let outbound = driver.outbound(prompt)?;
    let mut retried = false;
    let response = loop {
        let failure = match post(&outbound, prompt.timeout_seconds).await {
            Ok(response) if response.successful() => break response,
            Ok(response) => classify(driver, prompt.provider, &response),
            Err(error) => {
                return Err(AiError::Connection {
                    provider: prompt.provider.to_owned(),
                    cause: error.to_string(),
                }
                .into());
            }
        };
        match failure {
            Failure::Retry(seconds, _) if !retried => {
                retried = true;
                laravel::task::sleep(seconds.seconds()).await;
            }
            Failure::Retry(_, error) | Failure::Final(error) => return Err(error.into()),
        }
    };

    // PHP's `json()` reads an unreadable body as null, which fails validation as an unknown error.
    let data: Value = response.json().unwrap_or(Value::Null);
    driver.validate(&data)?;
    let (input, output) = driver.usage(&data);
    usage::record(input, output);
    let text = driver.text(&data);
    let structured = if prompt.schema.is_some() {
        decode_structured(&text)
    } else {
        Map::new()
    };

    Ok(Answer { text, structured })
}

async fn post(outbound: &Outbound, timeout_seconds: i64) -> Result<Response, HttpError> {
    let mut request = client::post(outbound.url.clone())
        .body(outbound.body.clone(), "application/json")
        .timeout(timeout_seconds.seconds());
    if let Some((name, value)) = &outbound.auth {
        request = request.header(name, value.clone());
    }

    request.await
}

/// A failed status: tried once more after a short `Retry-After`, or final.
enum Failure {
    Retry(i64, AiError),
    Final(AiError),
}

fn classify(driver: Driver, provider: &str, response: &Response) -> Failure {
    let status = response.status().as_u16();
    let body: Value = response.json().unwrap_or(Value::Null);
    let provider = provider.to_owned();

    if driver.is_invalid_api_key(status, &body) {
        return Failure::Final(AiError::InvalidApiKey {
            provider,
            status,
            summary: body_summary(response.bytes()),
        });
    }
    if is_insufficient_credits(status, &body) {
        return Failure::Final(AiError::InsufficientCredits { provider });
    }
    let error = match status {
        429 => AiError::RateLimited { provider },
        status if OVERLOADED_STATUSES.contains(&status) => AiError::Overloaded { provider, status },
        status => {
            return Failure::Final(AiError::Request {
                status,
                summary: body_summary(response.bytes()),
            });
        }
    };

    match retry_after(response) {
        Some(seconds) => Failure::Retry(seconds, error),
        None => Failure::Final(error),
    }
}

/// `HandlesFailoverErrors::isInsufficientCredits()`: a 402, or a 429 whose `error.code` or
/// `error.type` names a spent quota.
fn is_insufficient_credits(status: u16, body: &Value) -> bool {
    let names_spent_quota = |field: &str| {
        body["error"][field]
            .as_str()
            .is_some_and(|code| INSUFFICIENT_CREDIT_CODES.contains(&code))
    };

    status == 402 || (status == 429 && (names_spent_quota("code") || names_spent_quota("type")))
}

/// A `Retry-After` in whole seconds, ten at most.
fn retry_after(response: &Response) -> Option<i64> {
    let value = response.header("retry-after")?;
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    value
        .parse::<i64>()
        .ok()
        .filter(|seconds| *seconds <= MAX_RETRY_AFTER_SECONDS)
}

/// `DecodesStructuredOutput::decodeStructuredOutput()`, for the answers a JSON-mode model gives: the
/// JSON itself, or the JSON inside a markdown code fence, whole or with some of its backticks lost.
/// A list decodes to a map keyed by position, as PHP's arrays are. PHP's last resort, escaping stray
/// quotes inside object keys, isn't ported: a JSON-mode answer doesn't break its own keys.
#[must_use]
pub fn decode_structured(text: &str) -> Map<String, Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Map::new();
    }

    let fenced = code_fence(trimmed);
    let unfenced = unpaired_fence_candidates(trimmed);
    std::iter::once(trimmed.to_owned())
        .chain(fenced)
        .chain(unfenced)
        .find_map(|candidate| as_decoded_array(serde_json::from_str(&candidate).ok()?))
        .unwrap_or_default()
}

fn as_decoded_array(value: Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(map) => Some(map),
        Value::Array(items) => Some(
            items
                .into_iter()
                .enumerate()
                .map(|(index, item)| (index.to_string(), item))
                .collect(),
        ),
        _ => None,
    }
}

/// The contents of the first "```json … ```" fence (case-insensitive, the language optional).
fn code_fence(text: &str) -> Option<String> {
    static FENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?si)```(?:json)?\s*(.*?)\s*```").expect("a valid pattern"));

    FENCE
        .captures(text)
        .and_then(|captures| captures.get(1))
        .map(|contents| contents.as_str().trim().to_owned())
}

/// `decodeUnpairedFence()`: the payload without its leading backticks (and a `json` tag after
/// them), whole, up to its first stray "``", or up to its last.
fn unpaired_fence_candidates(text: &str) -> Vec<String> {
    let mut unfenced = text.trim_start_matches('`');
    if unfenced.len() != text.len() && unfenced.get(..4).is_some_and(|tag| tag.eq_ignore_ascii_case("json")) {
        unfenced = &unfenced[4..];
    }
    let before_first = unfenced.split_once("``").map_or(unfenced, |(before, _)| before);
    let before_last = unfenced.rsplit_once("``").map_or(unfenced, |(before, _)| before);

    let mut candidates = vec![unfenced.to_owned()];
    for candidate in [before_first, before_last] {
        if !candidates.iter().any(|seen| seen == candidate) {
            candidates.push(candidate.to_owned());
        }
    }

    candidates
}
