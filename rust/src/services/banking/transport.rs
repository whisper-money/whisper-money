//! The transport handling of the API-key banking clients.
//!
//! An unattended sync can do nothing about a provider being down or slow, so a timeout or a 5xx is
//! [`BankingError::Transient`]: the job logs it as a warning and leaves the connection's budget of
//! scheduled retries alone. The statuses the job acts on (401, 403, 429) and every other failure
//! stay as they are.

use laravel::http::client::{self, PendingRequest, Response};
use laravel::time::ToSpan;
use serde_json::Value;

use super::{BankingError, TransientFailure};
use crate::enums::BankingProvider;

tokio::task_local! {
    static WITHOUT_RETRY_PAUSES: ();
}

/// Seconds before each retry of a rate-limited request: none within [`without_retry_pauses`].
pub fn retry_pauses() -> impl Iterator<Item = i64> {
    let pauses: &[i64] = if skips_retry_pauses() { &[] } else { &[10, 30, 60] };

    pauses.iter().copied()
}

/// Runs a sync the user is watching, which a rate limit ends at once. Waiting it out takes most of
/// the job's two minutes, on one of the few workers their other connections are queued for, and a
/// second one would get the job killed before it could record the backoff.
pub async fn without_retry_pauses<F: Future>(sync: F) -> F::Output {
    WITHOUT_RETRY_PAUSES.scope((), sync).await
}

/// Whether the failure is a rate limit nobody waited out, for a syncer that otherwise does without
/// what a request would have given: what it writes would be short of it.
pub fn is_rate_limit_not_waited_out(error: &BankingError) -> bool {
    skips_retry_pauses() && super::kraken::is_rate_limited(error)
}

fn skips_retry_pauses() -> bool {
    WITHOUT_RETRY_PAUSES.try_with(|()| ()).is_ok()
}

/// A request builder that can't outlive 15 seconds. The connect timeout is app-wide, 10 seconds.
pub fn client(base_url: &str) -> PendingRequest {
    client::base_url(base_url).timeout(15.seconds())
}

/// Sends a request: the response when it succeeded, the failure translated otherwise. `log` sees
/// every failed response; `None` for a client built without one.
///
/// Retry a 429 around this call, on the error it returns, as Bitpanda's client does. Inside it, a
/// later attempt's failure would escape untranslated.
///
/// # Errors
///
/// [`BankingError::Transient`] for a timeout or a 5xx, the raw [`BankingError::Http`] otherwise.
pub async fn send(
    provider: BankingProvider,
    request: PendingRequest,
    log: Option<fn(&Response)>,
) -> Result<Response, BankingError> {
    match request.await {
        Ok(response) if response.successful() => Ok(response),
        Ok(response) => {
            if let Some(log) = log {
                log(&response);
            }
            Err(failed(provider, response))
        }
        Err(error) => Err(translated(provider, error)),
    }
}

/// A failed response, translated.
pub fn failed(provider: BankingProvider, response: Response) -> BankingError {
    if response.status().as_u16() >= 500 {
        return transient(
            provider,
            format!("{} could not serve the request right now.", provider.label()),
            Some(&response),
        );
    }

    client::Error::Status(Box::new(response)).into()
}

/// A request that never got an answer, translated.
pub fn translated(provider: BankingProvider, error: client::Error) -> BankingError {
    match error {
        client::Error::Connection(_) => {
            transient(provider, format!("{} did not respond in time.", provider.label()), None)
        }
        error => error.into(),
    }
}

/// What the clients log a failed response with: a warning for an outage, an error for anything
/// else, under `"{label} API error"`.
pub fn log_failure(label: &str, response: &Response) {
    let status = response.status().as_u16();
    let body = response.json::<Value>().ok();
    if status >= 500 {
        tracing::warn!(status, ?body, "{label} API error");
    } else {
        tracing::error!(status, ?body, "{label} API error");
    }
}

/// A transient failure with no provider code and no operation.
fn transient(provider: BankingProvider, message: String, response: Option<&Response>) -> BankingError {
    BankingError::Transient(TransientFailure {
        message,
        provider: Some(provider_value(provider)),
        status_code: response.map(|response| response.status().as_u16()),
        provider_code: None,
        operation: None,
        response: response.map(|response| Box::new(response.clone())),
    })
}

/// The provider as `banking_connections.provider` stores it.
pub(crate) fn provider_value(provider: BankingProvider) -> String {
    serde_json::to_value(provider)
        .ok()
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or_default()
}
