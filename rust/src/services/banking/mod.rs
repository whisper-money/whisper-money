//! `App\Services\Banking`: the providers a bank or broker connection goes through, and the
//! failures they classify (`App\Exceptions\Banking`).

pub mod account_name;
pub mod app_open_sync;
pub mod balance_sync;
pub mod bank_logo;
pub mod binance;
pub mod bitpanda;
pub mod closing_balance;
pub mod coinbase;
pub mod enable_banking;
pub mod enable_banking_syncer;
pub mod failures;
pub mod indexa_capital;
pub mod interactive_brokers;
pub mod kraken;
pub mod psu_headers;
pub mod transaction_description;
pub mod transaction_fingerprint;
pub mod transaction_settlement;
pub mod transaction_sync;
pub mod transport;
pub mod wise;

use std::borrow::Cow;
use std::fmt;

use laravel::http::client::{self, Response};

use crate::locale::translate;
use crate::support::request_exception;

/// Why a provider request failed, as `App\Exceptions\Banking` classifies it: the sync job and the
/// controllers act on the kind, never on the raw HTTP error.
#[derive(Clone, Debug)]
pub enum BankingError {
    /// The provider is down or flaky, not the user's to fix: `TransientBankingProviderException`.
    Transient(TransientFailure),
    /// The provider serves nothing more until the user authorizes the connection again:
    /// `ExpiredBankingSessionException`.
    ExpiredSession(String),
    /// Enable Banking refused our application's own credentials:
    /// `EnableBankingAppAuthenticationException`.
    AppAuthentication(AppAuthenticationFailure),
    /// One account is no longer reachable: `InaccessibleBankAccountException`.
    InaccessibleAccount(String),
    /// The bank refused the transactions window as too wide: `WrongTransactionsPeriodException`.
    WrongPeriod(String),
    /// A failed response none of the above covers, tagged with the endpoint it came from:
    /// `BankingRequestException`, which the sync job reads as a `RequestException` (a 429 lands
    /// here).
    Request {
        response: Box<Response>,
        operation: &'static str,
    },
    /// Anything else the HTTP client raised, unclassified: a 4xx on an interactive path, a body
    /// that isn't JSON. PHP lets these escape, so they become a 500.
    Http(client::Error),
    /// The credentials can't sign a request (no key file, not an RSA key): PHP's warning turned
    /// error, a 500.
    Configuration(String),
    /// A reply PHP can't read into what it expects (a bank without a name, say): its type error, a
    /// 500.
    Malformed(String),
    /// A `RequestException` a client raises over a response it makes up, with only a status and a
    /// body: Interactive Brokers answers `200` with the failure inside its XML.
    Raised { status: u16, body: String },
    /// The credentials authenticate, but the key lacks a permission the sync needs; the message
    /// names it for the user: `MissingProviderPermissionException`.
    MissingPermission(String),
    /// The JWT library refusing the key it was given to sign with: `DomainException`.
    Domain(String),
}

/// The failed response a `RequestException` carries: one the provider sent, or one a client made
/// up from what the provider said ([`BankingError::Raised`]), which has no headers and no URL.
#[derive(Clone, Copy, Debug)]
pub enum FailedReply<'a> {
    Sent(&'a Response),
    MadeUp { status: u16, body: &'a str },
}

impl FailedReply<'_> {
    #[must_use]
    pub fn status(&self) -> u16 {
        match self {
            Self::Sent(response) => response.status().as_u16(),
            Self::MadeUp { status, .. } => *status,
        }
    }

    #[must_use]
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Sent(response) => response.text(),
            Self::MadeUp { body, .. } => Cow::Borrowed(body),
        }
    }

    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        match self {
            Self::Sent(response) => response.header(name),
            Self::MadeUp { .. } => None,
        }
    }

    /// The URL asked, empty for a made-up reply.
    #[must_use]
    pub fn url(&self) -> &str {
        match self {
            Self::Sent(response) => response.url(),
            Self::MadeUp { .. } => "",
        }
    }
}

/// `TransientBankingProviderException`'s properties, and the failed response it wraps (its
/// `previous` `RequestException`) when the provider answered at all.
#[derive(Clone, Debug)]
pub struct TransientFailure {
    pub message: String,
    pub provider: Option<String>,
    pub status_code: Option<u16>,
    pub provider_code: Option<String>,
    pub operation: Option<String>,
    pub response: Option<Box<Response>>,
}

/// A 401 or 403 of Enable Banking that names no session or bank-side reason: what was rejected is
/// the token signed with our app key. Not a `RequestException`, whose 401 the sync job blames on the
/// user, and reported (once an hour), since nothing retries it away.
#[derive(Clone, Debug)]
pub struct AppAuthenticationFailure {
    pub status_code: u16,
    /// The last part of the path that isn't an id: `transactions`, `balances`, `sessions`.
    pub operation: Option<String>,
    /// The path asked for, without its ids.
    pub path: String,
    pub response: Option<Box<Response>>,
}

impl BankingError {
    pub(crate) fn transient(
        provider: &str,
        message: impl Into<String>,
        response: Option<&Response>,
        provider_code: Option<String>,
        operation: &str,
    ) -> Self {
        Self::Transient(TransientFailure {
            message: message.into(),
            provider: Some(provider.to_owned()),
            status_code: response.map(|response| response.status().as_u16()),
            provider_code,
            operation: Some(operation.to_owned()),
            response: response.map(|response| Box::new(response.clone())),
        })
    }

    /// The failed response, for the failures that are one (a `RequestException`).
    #[must_use]
    pub fn response(&self) -> Option<&Response> {
        match self {
            Self::Request { response, .. } => Some(response),
            Self::Http(error) => error.response(),
            _ => None,
        }
    }

    /// The failed reply of a `RequestException`, sent or made up.
    #[must_use]
    pub fn failed_reply(&self) -> Option<FailedReply<'_>> {
        match self {
            Self::Raised { status, body } => Some(FailedReply::MadeUp { status: *status, body }),
            _ => self.response().map(FailedReply::Sent),
        }
    }

    /// The failed reply behind the failure, whether it is the failure itself or the one a
    /// transient failure wraps: the sync job's `requestFailure()`.
    #[must_use]
    pub fn underlying_reply(&self) -> Option<FailedReply<'_>> {
        match self {
            Self::Transient(failure) => failure.response.as_deref().map(FailedReply::Sent),
            Self::AppAuthentication(failure) => failure.response.as_deref().map(FailedReply::Sent),
            _ => self.failed_reply(),
        }
    }

    /// The endpoint the failure came from, for the failures that carry one
    /// (`CarriesBankingOperation`).
    #[must_use]
    pub fn operation(&self) -> Option<&str> {
        match self {
            Self::Transient(failure) => failure.operation.as_deref(),
            Self::AppAuthentication(failure) => failure.operation.as_deref(),
            Self::Request { operation, .. } => Some(operation),
            _ => None,
        }
    }

    /// The PHP exception class this failure ports, as the sync logs record it.
    #[must_use]
    pub fn stored_class(&self) -> &'static str {
        match self {
            Self::Transient(_) => "App\\Exceptions\\Banking\\TransientBankingProviderException",
            Self::ExpiredSession(_) => "App\\Exceptions\\Banking\\ExpiredBankingSessionException",
            Self::AppAuthentication(_) => "App\\Exceptions\\Banking\\EnableBankingAppAuthenticationException",
            Self::InaccessibleAccount(_) => "App\\Exceptions\\Banking\\InaccessibleBankAccountException",
            Self::WrongPeriod(_) => "App\\Exceptions\\Banking\\WrongTransactionsPeriodException",
            Self::Request { .. } => "App\\Exceptions\\Banking\\BankingRequestException",
            Self::Http(client::Error::Connection(_)) => "Illuminate\\Http\\Client\\ConnectionException",
            Self::Http(error) if error.response().is_some() => "Illuminate\\Http\\Client\\RequestException",
            Self::Raised { .. } => "Illuminate\\Http\\Client\\RequestException",
            Self::Http(_) | Self::Malformed(_) => "TypeError",
            Self::Configuration(_) => "ErrorException",
            Self::Domain(_) => "DomainException",
            Self::MissingPermission(_) => "App\\Exceptions\\Banking\\MissingProviderPermissionException",
        }
    }

    #[must_use]
    pub const fn is_transient(&self) -> bool {
        matches!(self, Self::Transient(_))
    }
}

impl TransientFailure {
    /// Whether the bank behind the provider failed (`400 ASPSP_ERROR`), rather than the provider.
    #[must_use]
    pub fn is_bank_connector_failure(&self) -> bool {
        self.provider_code.as_deref() == Some("ASPSP_ERROR")
    }

    /// What to tell a user who was waiting on the provider when it failed: the outage is not
    /// theirs to fix, only to wait out.
    #[must_use]
    pub fn user_message() -> String {
        translate("The bank connection service isn't responding right now. Please try again in a moment.")
    }
}

impl fmt::Display for BankingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transient(failure) => formatter.write_str(&failure.message),
            Self::AppAuthentication(failure) => write!(
                formatter,
                "EnableBanking rejected our application's credentials with {} on {}.",
                failure.status_code, failure.path
            ),
            Self::ExpiredSession(message)
            | Self::InaccessibleAccount(message)
            | Self::WrongPeriod(message)
            | Self::Configuration(message)
            | Self::Domain(message)
            | Self::MissingPermission(message)
            | Self::Malformed(message) => formatter.write_str(message),
            Self::Request { response, .. } => formatter.write_str(&request_exception::message(response)),
            Self::Http(client::Error::Status(response)) => formatter.write_str(&request_exception::message(response)),
            Self::Http(error) => write!(formatter, "{error}"),
            Self::Raised { status, body } => {
                formatter.write_str(&request_exception::message_for(*status, body.as_bytes()))
            }
        }
    }
}

impl std::error::Error for BankingError {}

impl From<client::Error> for BankingError {
    fn from(error: client::Error) -> Self {
        Self::Http(error)
    }
}

#[cfg(test)]
mod tests {
    /// A raw connection error or a 5xx that is not [`super::BankingError::Transient`] spends the
    /// connection's budget of failed syncs, which ends in it never syncing again until the user
    /// reconnects. `transport::client` and `transport::send` translate them.
    #[test]
    fn a_provider_client_makes_its_requests_through_transport() {
        // `enable_banking` classifies its own failures; `wise` predates `transport`.
        let own_client = ["enable_banking.rs", "transport.rs", "wise.rs"];
        let raw_request =
            regex::Regex::new(r"\bclient::(base_url|request|get|head|post|put|patch|delete)\(|\bPendingRequest::new\(")
                .expect("a pattern");
        let sources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/services/banking");

        let mut raw = Vec::new();
        for entry in std::fs::read_dir(sources).expect("the banking folder") {
            let path = entry.expect("an entry").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            // This file names the calls it forbids.
            if name == "mod.rs" || own_client.contains(&name.as_str()) {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("a source file");
            // Coinbase sends through Binance's `retrying_for`, which is `send` with retries.
            let sent = ["transport::send(", "retrying_for("]
                .iter()
                .any(|send| source.contains(send));
            if raw_request.is_match(&source) || (source.contains("transport::client(") && !sent) {
                raw.push(name);
            }
        }

        assert!(
            raw.is_empty(),
            "{raw:?} make raw HTTP requests: use transport::client and transport::send"
        );
    }
}
