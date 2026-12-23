//! What Sentry gets, as `sentry/sentry-laravel` sends it from PHP: the errors the app reports, its
//! log lines and its traces, with the user, request and job they belong to.
//!
//! That scope lives in Laravel's context, not in the SDK's hub: the hub of a tracing span is made
//! anew each time its task resumes, so what is set on it is gone after the next `.await`, and a
//! job's failure is reported after its span ended. The queue leaves it out of the payloads it
//! stores ([`without_scope`]), so a job doesn't start as the user who queued it.
//!
//! The breadcrumbs and feature flags PHP's SDK adds on its own are not sent. An error's type is
//! Rust's, so its issues are new ones in Sentry.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use laravel::context::{self, Context};
use laravel::http::Request;
use laravel::http::client::reqwest;
use laravel::queue::JobTimedOut;
use sentry::integrations::tracing::SpanLayer;
use sentry::protocol::{self, Event, Frame, Log, LogLevel, Mechanism, Stacktrace};
use sentry::transports::ReqwestHttpTransportOptions;
use sentry::{
    Client, ClientInitGuard, ClientOptions, Hub, Scope, TransactionOrSpan, Transport, TransportFactory,
    TransportOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tracing::{Level, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{LevelFilter, Targets, filter_fn};
use tracing_subscriber::registry::LookupSpan;

use crate::config::sentry::Sentry;
use crate::models::User;
use crate::services::banking::BankingError;

/// The hidden context value the scope is kept in.
const SCOPE: &str = "sentry";

/// Headers whose value PHP's SDK filters out (`HttpHeaderCollector::DEFAULT_PII_SANITIZE_HEADERS`).
const FILTERED_HEADERS: [&str; 6] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-forwarded-for",
    "x-real-ip",
];

/// What the current request or job adds to everything it sends.
#[derive(Default, Deserialize, Serialize)]
struct Recorded {
    user: Option<protocol::User>,
    request: Option<protocol::Request>,
    route: Option<String>,
    tags: BTreeMap<String, String>,
    contexts: BTreeMap<String, Map<String, Value>>,
}

impl Recorded {
    fn current() -> Self {
        Context::current()
            .and_then(|_| context::get_hidden(SCOPE))
            .unwrap_or_default()
    }
}

fn record(change: impl FnOnce(&mut Recorded)) {
    if laravel::config().section::<Sentry>().dsn.is_none() {
        return;
    }

    let mut recorded = Recorded::current();
    change(&mut recorded);
    context::add_hidden(SCOPE, recorded);
}

/// The trace of the current request or job, which isn't sent with the recorded scope.
fn current_span() -> Option<TransactionOrSpan> {
    Hub::current().configure_scope(|scope| scope.get_span())
}

/// The request being handled, without its cookies, nor the body, which PHP does send: it holds what the
/// user typed, passwords and amounts included.
pub fn set_request(request: &Request) {
    record(|recorded| {
        let request = protocol::Request {
            url: request.full_url().parse().ok(),
            method: Some(request.method().to_string()),
            query_string: request.uri().query().map(str::to_owned),
            headers: request
                .headers()
                .iter()
                .map(|(name, value)| {
                    let value = if FILTERED_HEADERS.contains(&name.as_str()) {
                        "[Filtered]".into()
                    } else {
                        String::from_utf8_lossy(value.as_bytes())
                    };

                    (name.to_string(), value.into_owned())
                })
                .collect(),
            ..protocol::Request::default()
        };
        if let Some(span) = current_span() {
            span.set_request(request.clone());
        }
        recorded.request = Some(request);
    });
}

/// The route the request matched, such as `/accounts/{account}`, which groups its errors.
pub fn set_route(uri: &str) {
    record(|recorded| recorded.route = Some(format!("/{}", uri.trim_start_matches('/'))));
}

/// Who the request or job is for: their id and email only.
pub fn set_user(user: &User) {
    record(|recorded| {
        recorded.user = Some(protocol::User {
            id: Some(user.id.to_string()),
            email: Some(user.email.clone()),
            ..protocol::User::default()
        });
    });
}

pub fn set_tag(name: &str, value: impl ToString) {
    record(|recorded| {
        if let Some(span) = current_span() {
            span.set_tag(name, value.to_string());
        }
        recorded.tags.insert(name.to_owned(), value.to_string());
    });
}

pub fn set_context(name: &str, fields: Map<String, Value>) {
    record(|recorded| {
        recorded.contexts.insert(name.to_owned(), fields);
    });
}

/// A queued job's payload without the scope of the code that dispatched it.
#[must_use]
pub fn without_scope(payload: String) -> String {
    let Ok(mut fields) = serde_json::from_str::<Value>(&payload) else {
        return payload;
    };
    let hidden = fields.get_mut("hidden_context").and_then(Value::as_object_mut);
    if hidden.and_then(|hidden| hidden.shift_remove(SCOPE)).is_none() {
        return payload;
    }

    fields.to_string()
}

/// Sends to Sentry once [`start`](Self::start) has run, which it does at boot when there is a DSN.
#[derive(Clone, Default)]
pub struct ErrorTracker(Arc<OnceLock<Connection>>);

struct Connection {
    client: Arc<Client>,
    sends_logs: bool,
    app_refusals: HourlyRefusals,
}

impl Connection {
    fn send_log(&self, log: Log, scope: &Scope) {
        if self.sends_logs {
            self.client.capture_log(log, scope);
        }
    }
}

impl ErrorTracker {
    /// Connects the SDK. What is still queued is sent when the guard drops.
    #[must_use]
    pub fn start(&self, config: &Sentry) -> Option<ClientInitGuard> {
        let dsn = config.dsn.clone()?;
        let traces_sample_rate = config.traces_sample_rate.clamp(0.0, 1.0);
        let mut options = ClientOptions::new()
            .maybe_release(config.release.clone())
            .environment(config.environment.clone())
            .sample_rate(config.sample_rate.clamp(0.0, 1.0))
            // Traced as in PHP: requests and jobs. Anything else a span starts on its own, such as
            // the queries a worker polls its queue with, is not.
            .traces_sampler(move |transaction| match transaction.operation() {
                "http.server" | "queue.process" => traces_sample_rate,
                _ => 0.0,
            })
            .transport(BoundedTransport);
        options.dsn = Some(dsn);

        let guard = sentry::init(options);
        if let Some(client) = Hub::current().client() {
            let _ = self.0.set(Connection {
                client,
                sends_logs: config.enable_logs,
                app_refusals: HourlyRefusals::default(),
            });
        }

        Some(guard)
    }

    /// Sends an error the app reported, and its log line.
    pub fn report(&self, error: &laravel::Error) {
        let Some(connection) = self.0.get() else { return };
        if is_expected(error) || !connection.app_refusals.lets_through(error) {
            return;
        }

        let recorded = Recorded::current();
        let mut event = event(error);
        event.transaction.clone_from(&recorded.route);
        event.request.clone_from(&recorded.request);
        let scope = scope(recorded);
        connection.client.capture_event(event, Some(&scope));

        let line = Log {
            level: LogLevel::Error,
            body: error.to_string(),
            trace_id: None,
            timestamp: SystemTime::now(),
            severity_number: None,
            attributes: protocol::Map::new(),
        };
        connection.send_log(line, &scope);
    }

    /// Sends the app's requests and jobs as traces, with what the framework does in them.
    pub fn traces<S>() -> impl Layer<S>
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        // Only the framework's own spans, without its bookkeeping: the SDK's HTTP client opens some
        // too.
        let framework = filter_fn(|metadata| {
            metadata.is_span()
                && metadata.target().starts_with("laravel::")
                && metadata.target() != "laravel::untraced"
                && *metadata.level() <= Level::DEBUG
        });

        SpanLayer::new().with_filter(framework.with_max_level_hint(LevelFilter::DEBUG))
    }

    /// Sends the log lines from `level` up, PHP's `sentry_logs` channel. Never below `info`: the
    /// SDK's own HTTP client logs there, and each line it sent would log another.
    pub fn logs<S>(&self, level: &str) -> impl Layer<S>
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        let targets = level
            .parse::<Targets>()
            .unwrap_or_else(|_| Targets::new().with_default(LevelFilter::ERROR));

        LogLayer(self.clone())
            .with_filter(LevelFilter::INFO)
            .with_filter(targets)
    }
}

/// Enable Banking refusing our own credentials, which every connection hits on every cycle while it
/// lasts: one event an hour, by status and endpoint, so a stray refusal doesn't hide a different
/// one. PHP counts them in the shared cache; here each process counts its own.
#[derive(Default)]
struct HourlyRefusals(Mutex<HashMap<(u16, Option<String>), Instant>>);

impl HourlyRefusals {
    fn lets_through(&self, error: &laravel::Error) -> bool {
        let Some(BankingError::AppAuthentication(refusal)) = error.downcast_ref() else {
            return true;
        };
        let mut reported = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (refusal.status_code, refusal.operation.clone());
        if reported
            .get(&key)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3600))
        {
            return false;
        }
        reported.insert(key, Instant::now());

        true
    }
}

/// The SDK's transport with the time limits of PHP's. It has none of its own, and the process waits
/// for the request under way when it ends, so a Sentry that never answers would keep it alive.
struct BoundedTransport;

impl TransportFactory for BoundedTransport {
    fn create_transport_with_options(&self, options: TransportOptions) -> Arc<dyn Transport> {
        let mut transport = ReqwestHttpTransportOptions::from(options);
        match reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(5))
            .build()
        {
            Ok(client) => transport = transport.with_client(client),
            Err(error) => tracing::warn!(%error, "Sentry's HTTP client couldn't be given its time limits"),
        }

        Arc::new(transport.build())
    }
}

struct LogLayer(ErrorTracker);

impl<S> Layer<S> for LogLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &tracing::Event<'_>, _context: tracing_subscriber::layer::Context<'_, S>) {
        if let Some(connection) = self.0.0.get()
            && !is_reported_error(event.metadata())
        {
            #[expect(deprecated, reason = "its replacement sends to the hub, whose scope is not ours")]
            let log = sentry::integrations::tracing::log_from_event::<S>(event, None);
            connection.send_log(log, &scope(Recorded::current()));
        }
    }
}

/// The line the framework logs for an error it reports, which [`ErrorTracker::report`] sends.
fn is_reported_error(metadata: &Metadata<'_>) -> bool {
    metadata.target() == "laravel::errors"
}

/// The SDK's scope, which links to the current trace, with what was recorded.
fn scope(recorded: Recorded) -> Scope {
    let mut scope = Hub::current().configure_scope(|scope| scope.clone());

    // PHP's `CommandStarting` tag, which its queue worker's jobs carry too.
    if recorded.request.is_none()
        && let Some(command) = command(std::env::args().skip(1))
    {
        scope.set_tag("command", command);
    }
    if recorded.user.is_some() {
        scope.set_user(recorded.user);
    }
    for (name, value) in recorded.tags {
        scope.set_tag(&name, value);
    }
    for (name, fields) in recorded.contexts {
        scope.set_context(&name, protocol::Context::Other(fields.into_iter().collect()));
    }

    scope
}

/// The command's name: the scheduler puts `--no-interaction` before it.
fn command(mut arguments: impl Iterator<Item = String>) -> Option<String> {
    arguments.find(|argument| !argument.starts_with('-'))
}

fn event(error: &laravel::Error) -> Event<'static> {
    let mut event = error.chain().next().map(sentry::event_from_error).unwrap_or_default();

    for exception in &mut event.exception {
        exception.mechanism = Some(Mechanism {
            ty: "generic".to_owned(),
            handled: Some(false),
            ..Mechanism::default()
        });
    }
    if let Some(exception) = event.exception.last_mut() {
        error.type_name().clone_into(&mut exception.ty);
        exception.stacktrace = stacktrace(error);
    }

    event
}

/// Sentry reads frames from the oldest call to the newest.
fn stacktrace(error: &laravel::Error) -> Option<Stacktrace> {
    let frames = error
        .frames()
        .into_iter()
        .rev()
        .map(|frame| Frame {
            function: frame.function,
            filename: frame.file,
            lineno: frame.line.map(u64::from),
            colno: frame.column.map(u64::from),
            in_app: Some(frame.in_app),
            ..Frame::default()
        })
        .collect::<Vec<_>>();

    (!frames.is_empty()).then(|| Stacktrace {
        frames,
        ..Stacktrace::default()
    })
}

/// What PHP never reports. Laravel leaves out every `abort()`, like the `503` of an export with no
/// browser to draw it; a `500` stays in, since the port writes `abort(500)` where PHP crashes. And
/// `bootstrap/app.php` leaves out the bank syncs that ran out of attempts, which the connection
/// records itself, as it does the bank's own failures PHP marks `ShouldntReport`.
#[must_use]
pub fn is_expected(error: &laravel::Error) -> bool {
    if let Some(error) = error.downcast_ref::<BankingError>() {
        return matches!(
            error,
            BankingError::Transient(_)
                | BankingError::ExpiredSession(_)
                | BankingError::InaccessibleAccount(_)
                | BankingError::WrongPeriod(_)
        );
    }
    if error.type_name().ends_with("::HttpError") {
        return error.status() != 500;
    }

    let message = error.to_string();
    message.contains("SyncBankingConnectionJob")
        && (error.is::<JobTimedOut>() || message.contains("has been attempted more than its"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::banking::AppAuthenticationFailure;

    #[test]
    fn our_credentials_refused_are_reported_once_an_hour_by_status_and_endpoint() {
        let refusals = HourlyRefusals::default();
        let refused = |status_code, operation: &str| {
            laravel::Error::from(BankingError::AppAuthentication(AppAuthenticationFailure {
                status_code,
                operation: Some(operation.to_owned()),
                path: format!("/accounts/{{id}}/{operation}"),
                response: None,
            }))
        };

        assert!(refusals.lets_through(&refused(401, "transactions")));
        assert!(!refusals.lets_through(&refused(401, "transactions")));
        assert!(refusals.lets_through(&refused(403, "transactions")));
        assert!(refusals.lets_through(&refused(401, "balances")));
        assert!(refusals.lets_through(&laravel::Error::msg("anything else")));
        assert!(refusals.lets_through(&laravel::Error::msg("anything else")));
    }

    #[test]
    fn the_command_is_the_first_argument_that_is_not_an_option() {
        let command = |line: &str| command(line.split_whitespace().map(str::to_owned));

        assert_eq!(command("queue:work database").as_deref(), Some("queue:work"));
        assert_eq!(
            command("--no-interaction banking:sync --all").as_deref(),
            Some("banking:sync")
        );
        assert_eq!(command(""), None);
    }
}
