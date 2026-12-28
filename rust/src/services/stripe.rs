//! Stripe's API, pinned to one version.

use std::fmt;
use std::time::Duration;

use laravel::http::client::{self, Backoff, PendingRequest, Response};

use serde_json::Value;

use crate::config::cashier::Cashier;

/// The shape of every object Stripe sends back depends on it.
const API_VERSION: &str = "2026-08-26.dahlia";

/// How long an answer is waited for, as long as Stripe's own SDK does.
const TIMEOUT: Duration = Duration::from_secs(80);

/// The wait before the first retry, doubled on each one after.
const FIRST_RETRY_AFTER: Duration = Duration::from_millis(500);

/// A request Stripe didn't carry out.
#[derive(Debug)]
pub enum StripeError {
    /// `STRIPE_SECRET` is empty, so nothing was sent.
    MissingKey,
    /// Stripe refused the request, or answered something that isn't JSON.
    Api {
        status: u16,
        /// Stripe's error code, such as `resource_missing`.
        code: Option<String>,
        message: String,
    },
    /// Stripe never answered.
    Http(client::Error),
}

impl fmt::Display for StripeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey => formatter.write_str(
                "No API key provided. Set your API key when constructing the StripeClient instance, or provide it on a per-request basis using the `api_key` key in the $opts argument.",
            ),
            Self::Api { message, .. } => formatter.write_str(message),
            Self::Http(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for StripeError {}

impl StripeError {
    /// Whether Stripe refused the request as made, rather than its key or the card. Too many
    /// requests (429) counts as one.
    #[must_use]
    pub fn is_invalid_request(&self) -> bool {
        matches!(
            self,
            Self::Api {
                status: 400 | 404 | 429,
                ..
            }
        )
    }

    /// Whether the card was declined, or needs its owner to confirm.
    #[must_use]
    pub fn is_card_refusal(&self) -> bool {
        matches!(self, Self::Api { status: 402, .. })
    }

    /// Whether Stripe refused because it knows no object by an id it was given.
    #[must_use]
    pub fn is_missing_resource(&self) -> bool {
        self.is_invalid_request() && matches!(self, Self::Api { code: Some(code), .. } if code == "resource_missing")
    }
}

/// A client of Stripe's API.
pub struct Stripe {
    config: Cashier,
    retries: u32,
}

impl Stripe {
    /// A client that sends each request once.
    #[must_use]
    #[allow(clippy::new_without_default, reason = "it reads the application's config")]
    pub fn new() -> Self {
        Self {
            config: laravel::config().section::<Cashier>().clone(),
            retries: 0,
        }
    }

    /// A request Stripe didn't answer, or says to send again, is sent up to `retries` more times. A
    /// write carries an idempotency key, so it is applied once. The framework's client also waits
    /// for as long as a `Retry-After` asks.
    #[must_use]
    pub const fn retrying(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn subscription(&self, id: &str, expand: &[&str]) -> Result<Value, StripeError> {
        self.retrieve("subscriptions", id, expand).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn update_subscription(&self, id: &str, params: &[(&str, &str)]) -> Result<Value, StripeError> {
        self.post(&resource("subscriptions", id), params).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn cancel_subscription(&self, id: &str, params: &[(&str, &str)]) -> Result<Value, StripeError> {
        self.send(client::delete(self.url(&resource("subscriptions", id))).query(params))
            .await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn invoice(&self, id: &str) -> Result<Value, StripeError> {
        self.retrieve("invoices", id, &[]).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn update_schedule(&self, id: &str, params: &[(&str, &str)]) -> Result<Value, StripeError> {
        self.post(&resource("subscription_schedules", id), params).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn release_schedule(&self, id: &str) -> Result<Value, StripeError> {
        self.post(&format!("{}/release", resource("subscription_schedules", id)), &[])
            .await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn subscription_item(&self, id: &str) -> Result<Value, StripeError> {
        self.get(&resource("subscription_items", id), &[]).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn customer(&self, id: &str, expand: &[&str]) -> Result<Value, StripeError> {
        self.retrieve("customers", id, expand).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn payment_intent(&self, id: &str, expand: &[&str]) -> Result<Value, StripeError> {
        self.retrieve("payment_intents", id, expand).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn confirm_payment_intent(&self, id: &str) -> Result<Value, StripeError> {
        self.post(&format!("{}/confirm", resource("payment_intents", id)), &[])
            .await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn price(&self, id: &str) -> Result<Value, StripeError> {
        self.retrieve("prices", id, &[]).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn coupon(&self, id: &str) -> Result<Value, StripeError> {
        self.retrieve("coupons", id, &[]).await
    }

    async fn retrieve(&self, collection: &str, id: &str, expand: &[&str]) -> Result<Value, StripeError> {
        let keys: Vec<String> = (0..expand.len()).map(|index| format!("expand[{index}]")).collect();
        let params: Vec<(&str, &str)> = keys.iter().map(String::as_str).zip(expand.iter().copied()).collect();

        self.get(&resource(collection, id), &params).await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn get(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, StripeError> {
        let request = client::get(self.url(path));

        self.send(if params.is_empty() {
            request
        } else {
            request.query(params)
        })
        .await
    }

    /// # Errors
    ///
    /// Fails when Stripe can't be asked or refuses.
    pub async fn post(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, StripeError> {
        let mut request = client::post(self.url(path)).form(params);
        if self.retries > 0 {
            request = request.header("Idempotency-Key", laravel::str::uuid().to_string());
        }

        self.send(request).await
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.config.api_base.trim_end_matches('/'))
    }

    async fn send(&self, request: PendingRequest) -> Result<Value, StripeError> {
        let Some(secret) = self.config.secret.as_deref().filter(|secret| !secret.is_empty()) else {
            return Err(StripeError::MissingKey);
        };

        let mut request = request
            .token(secret)
            .header("Stripe-Version", API_VERSION)
            .timeout(TIMEOUT);
        if self.retries > 0 {
            request = request
                .retry(self.retries + 1, Backoff::exponential(FIRST_RETRY_AFTER))
                .retry_when(|error, _attempt| should_retry(error));
        }

        match request.send().await {
            Ok(response) => read(&response),
            Err(client::Error::Status(response)) => read(&response),
            Err(error) => Err(StripeError::Http(error)),
        }
    }
}

/// Parameters named on the fly, as [`Stripe`]'s requests take them.
pub fn borrowed(params: &[(String, String)]) -> Vec<(&str, &str)> {
    params
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// The path of one of Stripe's objects, its id encoded so it can't reach another.
fn resource(collection: &str, id: &str) -> String {
    let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();

    format!("/v1/{collection}/{id}")
}

/// Whether to send the request again: Stripe never answered, asks for it in a header, was busy with
/// the same object (409) or broke.
fn should_retry(error: &client::Error) -> bool {
    let client::Error::Status(response) = error else {
        return matches!(error, client::Error::Connection(_));
    };

    match response.header("Stripe-Should-Retry") {
        Some("true") => true,
        Some("false") => false,
        _ => response.status() == 409 || response.server_error(),
    }
}

fn read(response: &Response) -> Result<Value, StripeError> {
    let status = response.status().as_u16();
    let body: Option<Value> = response.json().ok();

    match body {
        Some(body) if response.successful() => Ok(body),
        body => {
            let error = body.as_ref().map_or(&Value::Null, |body| &body["error"]);

            Err(StripeError::Api {
                status,
                code: error["code"].as_str().map(str::to_owned),
                message: error["message"].as_str().map_or_else(
                    || format!("Stripe answered HTTP {status} without an object or an error message."),
                    str::to_owned,
                ),
            })
        }
    }
}
