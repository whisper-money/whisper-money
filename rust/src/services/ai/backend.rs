//! `App\Services\Ai\Contracts\CategorizationBackend`: where a chunk of transactions goes to be
//! categorized, Gemini (through laravel/ai) or TypeSafe AI's Jev.

use laravel::Error;
use serde_json::Value;

use super::catalog::CategoryCatalog;
use super::client::AiError;
use super::{gemini, jev};
use crate::config::ai::AiCategorization;
use crate::models::Transaction;

/// Why a backend got no answer for a chunk.
#[derive(Debug)]
pub enum BackendError {
    /// Some requests failed transiently after their last try: the answers that did come back
    /// (`TransientCategorizationException`). Never tried again in place, as those were billed.
    Transient { message: String, results: Vec<Value> },
    /// Any other failure: a provider down or busy (laravel/ai's `FailoverableException` and
    /// `ConnectionException`) or a bug.
    Failed(Error),
}

impl BackendError {
    /// A transient failure as its message and the answers that came back, worth a deferred retry;
    /// any other failure as the error to report.
    ///
    /// # Errors
    ///
    /// The failure, when it isn't transient.
    pub fn into_transient(self) -> Result<(String, Vec<Value>), Error> {
        match self {
            Self::Transient { message, results } => Ok((message, results)),
            Self::Failed(error) if error.downcast_ref::<AiError>().is_some_and(AiError::is_transient) => {
                Ok((error.to_string(), Vec::new()))
            }
            Self::Failed(error) => Err(error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Gemini,
    Jev,
}

impl Backend {
    /// The raw answers for the transactions of `chunk` the model placed.
    ///
    /// # Errors
    ///
    /// Fails when the provider gives no answer for some of them.
    pub async fn categorize(
        self,
        chunk: &[Transaction],
        catalog: &CategoryCatalog,
    ) -> Result<Vec<Value>, BackendError> {
        match self {
            Self::Gemini => gemini::categorize(chunk, catalog).await.map_err(BackendError::Failed),
            Self::Jev => jev::categorize(chunk, catalog).await,
        }
    }

    /// What the transactions it categorizes record as `ai_model`.
    #[must_use]
    pub fn model(self) -> String {
        match self {
            Self::Gemini => laravel::config().section::<AiCategorization>().model.clone(),
            Self::Jev => jev::model(),
        }
    }
}
