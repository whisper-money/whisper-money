//! `App\Services\Banking\Concerns\TranslatesTransportFailures`: the transport handling of the
//! API-key banking clients.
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

/// `transportClient()`: a request builder that can't outlive 15 seconds. PHP also connects within
/// 5; the client's connect timeout is app-wide (10).
pub fn client(base_url: &str) -> PendingRequest {
    client::base_url(base_url).timeout(15.seconds())
}

/// `translateTransportFailures()` around a request whose failed response `throw()`s: the response
/// when it succeeded, the failure translated otherwise. `log` is the client's `throw` callback,
/// which sees every failed response; `None` for a client built without one.
///
/// Retry a 429 around this call, on the error it returns, as `BitpandaClient::get()` does. Inside
/// it, a later attempt's failure would escape untranslated.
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

/// A failed response as `$response->throw()` raises it, translated.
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

/// The `throw` callback the clients log a failed response with: a warning for an outage, an error
/// for anything else, under `"{label} API error"`.
pub fn log_failure(label: &str, response: &Response) {
    let status = response.status().as_u16();
    let body = response.json::<Value>().ok();
    if status >= 500 {
        tracing::warn!(status, ?body, "{label} API error");
    } else {
        tracing::error!(status, ?body, "{label} API error");
    }
}

/// `TransientBankingProviderException` as the trait raises it: no provider code, no operation.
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
