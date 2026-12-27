//! Outbound HTTP in tests: the stubs `/_test/http-stubs` programs and the requests
//! `/_test/http-requests` lists. They work on everything sent through `laravel::http::client`.

use std::collections::BTreeMap;

use laravel::http::client::{self, FakeHandler, HttpFake};
use serde::Deserialize;
use serde_json::{Value, json};

/// The responses for the URLs that match `url`, as `Http::fake(['url' => …])` gives them in PHP.
#[derive(Debug, Deserialize)]
pub struct Stub {
    /// `*` matches anything, and the pattern may match anywhere in the URL.
    url: String,
    responses: Vec<StubResponse>,
    /// Answer with `responses` in turn (`Http::sequence()`), instead of always the first.
    #[serde(default)]
    sequence: bool,
    /// What a sequence answers once it ran out; without it, an exhausted sequence fails the request.
    #[serde(default)]
    when_empty: Option<StubResponse>,
}

#[derive(Debug, Deserialize)]
pub struct StubResponse {
    #[serde(default = "ok")]
    status: u16,
    #[serde(default)]
    body: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    /// Fail as an unreachable server would (`Http::failedConnection()`), with no response.
    #[serde(default)]
    connection_failed: bool,
}

/// What `/_test/http-stubs` receives.
#[derive(Debug, Deserialize)]
pub struct Stubs {
    stubs: Vec<Stub>,
    /// Fail a request no stub matches (`Http::preventStrayRequests()`), instead of answering it
    /// with an empty `200`.
    #[serde(default)]
    prevent_stray_requests: bool,
}

impl Stubs {
    pub fn len(&self) -> usize {
        self.stubs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stubs.is_empty()
    }

    /// A fake that answers with the stubs, matched in order. Either way, a test never reaches the
    /// network.
    pub fn fake(self) -> HttpFake {
        let fake = if self.prevent_stray_requests {
            client::fake().prevent_stray_requests()
        } else {
            client::fake()
        };

        self.stubs.into_iter().fold(fake, |fake, stub| {
            let url = stub.url.clone();
            fake.with(&url, stub.handler())
        })
    }
}

/// The requests the fake answered, oldest first.
pub fn requests(fake: &HttpFake) -> Vec<Value> {
    fake.sent()
        .iter()
        .map(|request| {
            let headers: BTreeMap<&str, &str> = request
                .headers()
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)))
                .collect();

            json!({
                "method": request.method().as_str(),
                "url": request.url(),
                "headers": headers,
                "body": String::from_utf8_lossy(request.body()),
            })
        })
        .collect()
}

impl Stub {
    fn handler(self) -> FakeHandler {
        let mut responses = self.responses.into_iter();

        if !self.sequence {
            return responses.next().map_or_else(|| 200.into(), StubResponse::handler);
        }

        let sequence = responses.fold(client::sequence(), |sequence, response| {
            sequence.push(response.handler())
        });

        match self.when_empty {
            Some(response) => sequence.when_empty(response.handler()).into(),
            None => sequence.into(),
        }
    }
}

impl StubResponse {
    fn handler(self) -> FakeHandler {
        if self.connection_failed {
            return client::failed_connection();
        }

        self.headers
            .iter()
            .fold(
                client::response().status(self.status).body(self.body),
                |response, (name, value)| response.header(name, value),
            )
            .into()
    }
}

const fn ok() -> u16 {
    200
}
