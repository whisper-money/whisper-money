//! Stripe standing in for itself in the cross-checks against PHP: the answers a fixture recorded, and
//! each request as the fixture records it.

use std::collections::BTreeMap;
use std::future::{IntoFuture, poll_fn};
use std::task::Poll;

use laravel::http::client as http;
use serde_json::{Value, json};

/// Stripe giving the answers PHP got, in order.
pub fn stripe_answering(sent: &Value) -> http::HttpFake {
    stripe_answering_after(http::fake(), sent)
}

/// [`stripe_answering`] for every request the handlers `fake` already has don't take.
pub fn stripe_answering_after(fake: http::HttpFake, sent: &Value) -> http::HttpFake {
    let mut answers = http::sequence();
    for request in sent.as_array().expect("requests") {
        let status = u16::try_from(request["answer"]["status"].as_u64().expect("a status")).expect("a status");
        answers = answers.push(http::response().status(status).json(request["answer"]["json"].clone()));
    }

    fake.with("*", answers.when_empty(http::response().status(418).json(json!({}))))
}

/// A request as the fixture records it. A write PHP sends once carries no idempotency key here.
pub fn seen(request: &http::Request) -> Value {
    let url = url::Url::parse(request.url()).expect("a URL");
    let params: BTreeMap<String, String> = if request.method().as_str() == "POST" {
        url::form_urlencoded::parse(request.body()).into_owned().collect()
    } else {
        url.query_pairs().into_owned().collect()
    };

    json!({
        "method": request.method().as_str(),
        "path": url.path(),
        "params": params,
        "authorization": request.header("Authorization"),
        "version": request.header("Stripe-Version"),
        "retries": if request.header("Idempotency-Key").is_some() { 1 } else { 0 },
    })
}

/// Sends a request and drops it, as a browser that leaves does, once Stripe has been written to.
pub async fn leave_once_written(request: impl IntoFuture, stripe: &http::HttpFake) {
    let mut request = Box::pin(request.into_future());
    poll_fn(|context| {
        let written = stripe.sent().iter().any(|request| request.method().as_str() == "POST");
        if written || request.as_mut().poll(context).is_ready() {
            return Poll::Ready(());
        }

        Poll::Pending
    })
    .await;
}
