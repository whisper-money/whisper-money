//! TypeSafe AI's Jev decision model: `JevClient`, the HTTP plumbing (endpoint, token, what counts
//! as a transient failure, the backoff, the in-place retry), and `JevCategorizationBackend`.
//!
//! Jev takes one `state` per request, so each transaction is its own request, sent concurrently.
//! Its choices are the categories of the transaction's direction (and the hidden ones), which keeps
//! it from crossing spending and income and trims the billed criteria. A rate-limited, overloaded or
//! unreachable request is tried again in place after a short backoff; what still fails drops only
//! its own transaction, and the rest of the chunk comes back with a [`BackendError::Transient`]. Any
//! other failed request (401, 422) is reported and dropped.
//!
//! Partial: laravel-rust's requests have no per-request connect timeout, so the 5 seconds
//! `JevClient` gives one is the client's default instead.

use laravel::http::client::{self, Error as HttpError, Response};
use laravel::stream::{self, StreamExt};
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};

use super::backend::BackendError;
use super::catalog::CategoryCatalog;
use super::usage;
use crate::config::ai::{AiCategorization, TypeSafe};
use crate::enums::CategoryCashflowDirection;
use crate::models::Transaction;
use crate::support::{money, php_json, php_value};

const ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";

/// How many tries a request gets, the first included.
const MAX_ATTEMPTS: u32 = 3;

/// The seconds a request waits for its answer.
const TIMEOUT_SECONDS: i64 = 30;

/// The choice for "no category fits".
const NO_CATEGORY: &str = "none";

/// `JevClient::model()`: what the transactions Jev categorizes record as `ai_model`.
#[must_use]
pub fn model() -> String {
    laravel::config().section::<TypeSafe>().model.clone()
}

/// One authenticated request to Jev, its body written as PHP's `json_encode` writes it.
async fn post(body: &Value, timeout_seconds: i64) -> Result<Response, HttpError> {
    let key = TypeSafe::key().await.ok().flatten().unwrap_or_default();

    let sent = client::post(ENDPOINT)
        .token(key)
        .accept_json()
        .body(php_json::encode(body), "application/json")
        .timeout(timeout_seconds.seconds())
        .await;
    if let Ok(response) = &sent {
        let usage = response.json::<Value>().unwrap_or_default();
        let count = |key: &str| usage["usage"].get(key).map_or(0, php_value::int);
        usage::record(count("input_tokens"), count("output_tokens"));
    }

    sent
}

/// `JevClient::isTransient()`: unreachable (a `ConnectionException`), rate-limited or any server
/// error.
pub fn is_transient(sent: &Result<Response, HttpError>) -> bool {
    match sent {
        Ok(response) => response.status().as_u16() == 429 || response.server_error(),
        Err(error) => matches!(error, HttpError::Connection(_)),
    }
}

/// `JevClient::send()`: one request, tried again in place while it fails transiently, `attempts`
/// times at most (the first included): the response, failed or not, or `None` once every try failed
/// transiently.
///
/// # Errors
///
/// Fails when the request can't be sent at all (an invalid body or URL).
pub async fn send(body: &Value, timeout_seconds: i64, attempts: u32) -> Result<Option<Response>, HttpError> {
    for attempt in 1.. {
        let sent = post(body, timeout_seconds).await;
        if !is_transient(&sent) {
            return sent.map(Some);
        }
        if attempt >= attempts {
            break;
        }
        back_off(attempt).await;
    }

    Ok(None)
}

/// `Http::pool()` over Jev: one request per body, `services.typesafe.concurrency` at a time, each
/// tried once; what each got, in the bodies' order.
pub async fn pool(bodies: Vec<Value>) -> Vec<Result<Response, HttpError>> {
    let concurrency = usize::try_from(laravel::config().section::<TypeSafe>().concurrency)
        .unwrap_or(1)
        .max(1);

    stream::iter(bodies)
        .map(|body| async move { post(&body, TIMEOUT_SECONDS).await })
        .buffered(concurrency)
        .collect()
        .await
}

/// `JevClient::backOff()`: a second per attempt made.
async fn back_off(attempt: u32) {
    laravel::task::sleep(i64::from(attempt).seconds()).await;
}

/// `JevCategorizationBackend::categorize()`: Jev's raw answer for each transaction of `chunk` it
/// placed, as the Gemini backend gives them.
///
/// # Errors
///
/// Fails with [`BackendError::Transient`], carrying the answers that came back, when some requests
/// still fail transiently after the last try.
pub async fn categorize(chunk: &[Transaction], catalog: &CategoryCatalog) -> Result<Vec<Value>, BackendError> {
    let mut pending: Vec<&Transaction> = chunk.iter().collect();
    let mut results = Vec::new();

    for attempt in 1.. {
        let (answered, lost) = send_each(&pending, catalog).await;
        results.extend(answered);
        if lost.is_empty() {
            break;
        }
        if attempt == MAX_ATTEMPTS {
            return Err(BackendError::Transient {
                message: format!("Jev dropped {} of {} requests.", lost.len(), chunk.len()),
                results,
            });
        }
        pending = lost;
        back_off(attempt).await;
    }

    Ok(results)
}

/// One request per transaction, `services.typesafe.concurrency` at a time: the answers, and the
/// transactions lost to a transient failure.
async fn send_each<'a>(
    transactions: &[&'a Transaction],
    catalog: &CategoryCatalog,
) -> (Vec<Value>, Vec<&'a Transaction>) {
    let threshold = laravel::config()
        .section::<AiCategorization>()
        .jev_unambiguous_threshold;
    let bodies: Vec<Value> = transactions
        .iter()
        .map(|transaction| body(transaction, catalog))
        .collect();
    let sent = pool(bodies).await;

    let (mut results, mut lost) = (Vec::new(), Vec::new());
    for (transaction, sent) in transactions.iter().zip(sent) {
        if is_transient(&sent) {
            lost.push(*transaction);
            continue;
        }
        match sent.and_then(Response::ensure_successful) {
            Ok(response) => results.push(result(transaction, &response, threshold)),
            Err(error) => laravel::report(error),
        }
    }

    (results, lost)
}

fn body(transaction: &Transaction, catalog: &CategoryCatalog) -> Value {
    let direction = if transaction.amount < 0 {
        CategoryCashflowDirection::Outflow
    } else {
        CategoryCashflowDirection::Inflow
    };

    json!({
        "model": model(),
        "state": {
            "text": transaction.description,
            "amount": money::to_major(transaction.amount, &transaction.currency_code),
            "direction": direction,
            "creditor_name": transaction.creditor_name,
            "debtor_name": transaction.debtor_name,
        },
        "questions": {
            "category": {
                "type": "choice",
                "instructions": "Pick the category this bank transaction of a personal-finance app user belongs to. Choose \"none\" if no category fits; do not guess.",
                "criteria": criteria(catalog, direction),
            },
            "merchant_unambiguous": {
                "type": "noul",
                "instructions": "Does this counterparty/merchant reliably map to the chosen category for every future transaction (e.g. \"Netflix\" is always Subscriptions, \"Mercadona\" always Groceries)? It does not when the right category depends on the specific purchase (e.g. \"Amazon\", \"PayPal\", a generic bank transfer, an ATM withdrawal).",
            },
        },
    })
}

/// The categories of the transaction's direction and the hidden ones (transfers and the like, which
/// move money either way), by catalog index, then "none".
fn criteria(catalog: &CategoryCatalog, direction: CategoryCashflowDirection) -> Map<String, Value> {
    let mut criteria: Map<String, Value> = catalog
        .options()
        .iter()
        .filter(|option| [direction, CategoryCashflowDirection::Hidden].contains(&option.direction))
        .map(|option| (option.index.to_string(), json!(option.path)))
        .collect();
    criteria.insert(NO_CATEGORY.to_owned(), json!("No category fits"));

    criteria
}

fn result(transaction: &Transaction, response: &Response, threshold: f64) -> Value {
    let mut data = response.json::<Value>().unwrap_or(Value::Null);
    let answers = data["answers"].take();
    let category = &answers["category"];
    let mut result = json!({
        "ref": transaction.id,
        "confidence": php_value::float(&category["confidence"]),
        "merchant_unambiguous": php_value::float(&answers["merchant_unambiguous"]["noul"]) >= threshold,
    });
    let choice = &category["choice"];
    if php_value::is_numeric(choice) {
        result["category_index"] = json!(php_value::int(choice));
    }

    result
}
