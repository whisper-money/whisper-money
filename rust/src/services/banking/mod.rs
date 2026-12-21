//! `App\Services\Banking`: the providers a bank or broker connection goes through, and the
//! failures they classify (`App\Exceptions\Banking`).

pub mod account_name;
pub mod balance_sync;
pub mod bitpanda;
pub mod enable_banking;
pub mod enable_banking_syncer;
pub mod indexa_capital;
pub mod transaction_description;
pub mod transaction_fingerprint;
pub mod transaction_settlement;
pub mod transaction_sync;
pub mod transport;
pub mod wise;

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

    /// The failed response behind the failure, whether it is the failure itself or the one a
    /// transient failure wraps: the sync job's `requestFailure()`.
    #[must_use]
    pub fn underlying_response(&self) -> Option<&Response> {
        match self {
            Self::Transient(failure) => failure.response.as_deref(),
            _ => self.response(),
        }
    }

    /// The endpoint the failure came from, for the failures that carry one
    /// (`CarriesBankingOperation`).
    #[must_use]
    pub fn operation(&self) -> Option<&str> {
        match self {
            Self::Transient(failure) => failure.operation.as_deref(),
            Self::Request { operation, .. } => Some(operation),
            _ => None,
        }
    }

    /// The PHP exception class this failure ports, as the sync logs record it.
    #[must_use]
    pub fn php_class(&self) -> &'static str {
        match self {
            Self::Transient(_) => "App\\Exceptions\\Banking\\TransientBankingProviderException",
            Self::ExpiredSession(_) => "App\\Exceptions\\Banking\\ExpiredBankingSessionException",
            Self::InaccessibleAccount(_) => "App\\Exceptions\\Banking\\InaccessibleBankAccountException",
            Self::WrongPeriod(_) => "App\\Exceptions\\Banking\\WrongTransactionsPeriodException",
            Self::Request { .. } => "App\\Exceptions\\Banking\\BankingRequestException",
            Self::Http(client::Error::Connection(_)) => "Illuminate\\Http\\Client\\ConnectionException",
            Self::Http(error) if error.response().is_some() => "Illuminate\\Http\\Client\\RequestException",
            Self::Http(_) | Self::Malformed(_) => "TypeError",
            Self::Configuration(_) => "ErrorException",
        }
    }

    #[must_use]
    pub const fn is_transient(&self) -> bool {
        matches!(self, Self::Transient(_))
    }
}

impl TransientFailure {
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
            Self::ExpiredSession(message)
            | Self::InaccessibleAccount(message)
            | Self::WrongPeriod(message)
            | Self::Configuration(message)
            | Self::Malformed(message) => formatter.write_str(message),
            Self::Request { response, .. } => formatter.write_str(&request_exception::message(response)),
            Self::Http(client::Error::Status(response)) => formatter.write_str(&request_exception::message(response)),
            Self::Http(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for BankingError {}

impl From<client::Error> for BankingError {
    fn from(error: client::Error) -> Self {
        Self::Http(error)
    }
}
