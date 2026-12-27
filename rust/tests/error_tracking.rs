//! What Sentry gets, compared with what PHP sends it (`fixtures/sentry-by-php.php`): the errors of
//! requests, commands and jobs, the scope they carry, what is left out, and the log lines. The DSN
//! points at a server of the test's own, so nothing leaves the machine.

use std::error::Error;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::config::sentry::Sentry;
use app::enums::{BankingProvider, BankingSyncTrigger};
use app::jobs::ai::CategorizeImportedTransactionsJob;
use app::jobs::banking::SyncBankingConnectionJob;
use app::jobs::{ProcessFullImportJob, UndoImportJob};
use app::models::{BankingConnection, Import, PersonalAccessToken, User};
use app::services::banking::{AppAuthenticationFailure, BankingError, TransientFailure};
use app::services::error_tracking::ErrorTracker;
use laravel::db;
use laravel::event::Event;
use laravel::model::create;
use laravel::queue::events::{JobOutcome, JobProcessed};
use laravel::queue::{Queueable, job};
use laravel::rate_limit::{self, Limit};
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde::Serialize;
use serde_json::{Value, json};
use tracing_subscriber::layer::SubscriberExt;

const FIXTURE: &str = include_str!("fixtures/sentry-by-php.json");

const PATH: &str = "/sentry-probe/42?tab=all&token=secret";

/// The headers of PHP's requests, those `Request::create` adds included.
const HEADERS: [(&str, &str); 4] = [
    ("host", "localhost"),
    ("user-agent", "probe/1"),
    ("accept-language", "en-us,en;q=0.5"),
    ("accept-charset", "ISO-8859-1,utf-8;q=0.7,*;q=0.7"),
];

/// Stands in for Sentry: takes envelopes over HTTP and keeps their items.
#[derive(Clone)]
struct FakeSentry {
    dsn: String,
    items: Arc<Mutex<Vec<(String, Value)>>>,
}

impl FakeSentry {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = listener.local_addr().expect("the address");
        let fake = Self {
            dsn: format!("http://public@{address}/1"),
            items: Arc::default(),
        };
        let items = Arc::clone(&fake.items);
        std::thread::spawn(move || {
            for connection in listener.incoming().map_while(Result::ok) {
                let items = Arc::clone(&items);
                std::thread::spawn(move || while take_envelope(&connection, &items).is_some() {});
            }
        });

        fake
    }

    /// Everything sent so far, as the fixture writes it: `{"event": …}` or `{"log": …}`.
    fn take(&self) -> Vec<Value> {
        let client = sentry::Hub::current().client().expect("a connection to Sentry");
        assert!(client.flush(Some(Duration::from_secs(10))), "the fake answers");

        std::mem::take(&mut *self.items.lock().expect("the items"))
            .into_iter()
            .flat_map(|(kind, payload)| match kind.as_str() {
                "event" => vec![json!({ "event": event(&payload) })],
                "log" => payload["items"]
                    .as_array()
                    .expect("the lines")
                    .iter()
                    .map(|line| json!({ "log": log(line) }))
                    .collect(),
                // The SDK's own counts of what it sampled out.
                "client_report" => vec![],
                _ => vec![json!({ kind: payload })],
            })
            .collect()
    }
}

/// Reads one request and answers it, until the client hangs up.
fn take_envelope(connection: &TcpStream, items: &Mutex<Vec<(String, Value)>>) -> Option<()> {
    let mut reader = BufReader::new(connection);
    let mut length = 0;
    let mut line = String::new();
    while reader.read_line(&mut line).ok()? > 0 && line != "\r\n" {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
        line.clear();
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok().filter(|()| length > 0)?;

    let body = String::from_utf8(body).expect("an envelope in UTF-8");
    let lines = body.lines().skip(1).collect::<Vec<_>>();
    for item in lines.as_chunks::<2>().0 {
        let header: Value = serde_json::from_str(item[0]).expect("an item's header");
        let kind = header["type"].as_str().expect("a type").to_owned();
        let payload = serde_json::from_str(item[1]).expect("an item's payload");
        items.lock().expect("the items").push((kind, payload));
    }

    let mut connection = connection;
    connection
        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
        .ok()
}

fn event(event: &Value) -> Value {
    let or_null = |value: &Value| {
        if value.as_object().is_some_and(serde_json::Map::is_empty) {
            Value::Null
        } else {
            value.clone()
        }
    };
    let mut tags = event["tags"].clone();
    // The test binary's own argument.
    tags.as_object_mut().map(|tags| tags.remove("command"));
    let mut contexts = event["contexts"].clone();
    for added_by_the_sdk in ["os", "rust", "device", "trace"] {
        contexts
            .as_object_mut()
            .map(|contexts| contexts.remove(added_by_the_sdk));
    }
    // How the SDK marks a context that isn't one of Sentry's own.
    for context in contexts
        .as_object_mut()
        .into_iter()
        .flat_map(serde_json::Map::values_mut)
        .filter_map(Value::as_object_mut)
    {
        assert_eq!(context.remove("type"), Some(json!("unknown")));
    }
    let mut request = event["request"].clone();
    if let Some(headers) = request.get_mut("headers").and_then(Value::as_object_mut) {
        headers.remove("content-length");
        headers.remove("sec-fetch-site");
    }

    json!({
        "environment": event["environment"],
        "release": event["release"],
        "transaction": event["transaction"],
        "user": event["user"],
        "tags": or_null(&tags),
        "contexts": or_null(&contexts),
        "request": request,
        "exceptions": event["exception"]["values"]
            .as_array()
            .expect("the exceptions")
            .iter()
            .map(|exception| &exception["value"])
            .collect::<Vec<_>>(),
    })
}

fn log(line: &Value) -> Value {
    let attributes = line["attributes"]
        .as_object()
        .expect("the attributes")
        .iter()
        .filter(|(name, _)| {
            !["sentry.", "server.", "os.", "code.", "parent_span_id"]
                .iter()
                .any(|own| name.starts_with(own))
        })
        .map(|(name, attribute)| (name.clone(), attribute["value"].clone()))
        .collect::<serde_json::Map<_, _>>();

    json!({
        "level": line["level"],
        "body": line["body"],
        "attributes": (!attributes.is_empty()).then_some(attributes),
    })
}

/// What PHP sent in a case, with this run's ids.
fn sent_by_php(case: &str, ids: &[(&str, String)]) -> Vec<Value> {
    let mut fixture = FIXTURE.to_owned();
    for (placeholder, id) in ids {
        fixture = fixture.replace(placeholder, id);
    }
    let fixture: Value = serde_json::from_str(&fixture).expect("the fixture");

    fixture[case]
        .as_array()
        .unwrap_or_else(|| panic!("PHP recorded {case}"))
        .clone()
}

/// PHP sends what the user typed too, which the port leaves out.
fn sent_by_php_without_body(case: &str, ids: &[(&str, String)]) -> Vec<Value> {
    let mut sent = sent_by_php(case, ids);
    let request = sent[0]["event"]["request"].as_object_mut().expect("the request");
    assert_eq!(request.remove("data").expect("PHP's body")["password"], "hunter2");

    sent
}

#[derive(Debug)]
struct Broken(&'static str, Option<Box<Self>>);

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl Error for Broken {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.1.as_deref().map(|cause| cause as &(dyn Error + 'static))
    }
}

async fn probe() -> laravel::Result<String> {
    Err(Broken("the probe broke", Some(Box::new(Broken("its cause", None)))))?
}

async fn unavailable() -> laravel::Result<String> {
    Err(laravel::abort_with(503, "down for a while"))
}

async fn write_lines() -> &'static str {
    tracing::info!(connection_id = "abc", count = 3, "an info line");
    tracing::warn!("a warning line");
    tracing::error!(ratio = 0.5, done = true, "an error line");
    tracing::debug!("a debug line");

    "logged"
}

#[derive(Queueable, Serialize)]
struct FailsTwice;

#[job(tries = 2, backoff = 0.seconds())]
impl FailsTwice {
    async fn handle(self) -> laravel::Result<()> {
        app::services::error_tracking::set_tag("probe", "yes");

        Err(laravel::Error::msg("this attempt broke"))
    }
}

/// Holds a megabyte after many polls, while another thread allocates half of one in its span, and
/// does it all off the request's task, as the routes that run to the end do.
async fn take_memory() -> laravel::Result<&'static str> {
    app::http::middleware::finished(async {
        for _ in 0..5_000 {
            tokio::task::yield_now().await;
        }
        let held = std::hint::black_box(vec![1_u8; MEGABYTE]);
        let span = tracing::Span::current();
        std::thread::scope(|threads| {
            threads.spawn(|| span.in_scope(|| drop(std::hint::black_box(vec![1_u8; MEGABYTE / 2]))));
        });
        tokio::task::yield_now().await;
        drop(held);
    })
    .await?;

    Ok("taken")
}

const MEGABYTE: usize = 1_000_000;

async fn queue_a_job() -> laravel::Result<&'static str> {
    FailsTwice.dispatch().await?;

    Ok("queued")
}

fn with_sentry() -> Application {
    let fake = FakeSentry::start();
    let dsn = fake.dsn.parse().expect("a DSN");

    app::testing::configure()
        .with_envs([
            ("SENTRY_ENVIRONMENT", "production"),
            ("SENTRY_RELEASE", "whisper-money@cross-check"),
            ("SENTRY_ENABLE_LOGS", "true"),
            ("SENTRY_TRACES_SAMPLE_RATE", "1"),
            ("SUBSCRIPTIONS_ENABLED", "false"),
            ("QUEUE_CONNECTION", "database"),
            ("CACHE_STORE", "database"),
        ])
        // The environment only gives one in production, where the test database isn't refreshed.
        .with_config(|config, _| config.section_mut::<Sentry>().dsn = Some(dsn))
        .with_services(move |app| {
            app.singleton(move |_| {
                let fake = fake.clone();
                async move { Ok(fake) }
            });
        })
        .with_events(|events, _| {
            // Fails in each job's own scope, once it ran.
            events.listen(|event: Event<JobProcessed>| async move {
                if event.outcome == JobOutcome::Succeeded {
                    laravel::report(laravel::Error::msg("the job broke"));
                }
            });
        })
        .with_routing(|routing, _| {
            routing
                .web(|route| {
                    route.get("/sentry-probe/{probe}", probe);
                    route.post("/sentry-probe/{probe}", probe);
                    route.get("/sentry-missing/{probe}", async || laravel::abort(404));
                    route.get("/sentry-unavailable/{probe}", unavailable);
                    route.get("/sentry-logs/{probe}", write_lines);
                    route.get("/sentry-queue", queue_a_job);
                    route.get("/sentry-memory", take_memory);
                })
                .api(|route| {
                    route.get("/v1/sentry-probe/{probe}", probe);
                });
        })
        .create()
}

async fn reader() -> laravel::Result<User> {
    create!(User::factory().onboarded() { email: "affected@example.com" }).await
}

fn sync(banking_connection: BankingConnection) -> SyncBankingConnectionJob {
    SyncBankingConnectionJob {
        banking_connection,
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    }
}

fn from_browser(mut request: TestRequest, user: Option<&User>) -> TestRequest {
    for (name, value) in HEADERS {
        request = request.header(name, value);
    }
    request = request.header("accept", "text/html");

    match user {
        Some(user) => request.acting_as(user),
        None => request,
    }
}

#[laravel::test(app = with_sentry)]
async fn sentry_gets_what_php_sends_it_of_a_failed_request(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let user = reader().await?;
    let ids = [("<user>", user.id.to_string())];

    for (who, user) in [("guest", None), ("user", Some(&user))] {
        from_browser(app.get(PATH), user).await.assert_status(500);
        assert_eq!(
            fake.take(),
            sent_by_php(&format!("GET sentry-probe {who}"), &ids),
            "{who}"
        );

        from_browser(app.get("/sentry-missing/42"), user)
            .await
            .assert_status(404);
        from_browser(app.get("/sentry-unavailable/42"), user)
            .await
            .assert_status(503);
        assert_eq!(
            fake.take(),
            sent_by_php(&format!("GET sentry-unavailable {who}"), &ids),
            "{who}"
        );
    }

    from_browser(app.post("/sentry-probe/42"), Some(&user))
        .header("authorization", "Bearer secret")
        .header("cookie", "a=b")
        .form(json!({ "amount": "1200", "password": "hunter2" }))
        .await
        .assert_status(500);
    assert_eq!(fake.take(), sent_by_php_without_body("POST sentry-probe user", &ids));

    from_browser(app.post("/sentry-probe/42"), None)
        .json(json!({ "amount": 1200, "password": "hunter2" }))
        .header("accept", "text/html")
        .await
        .assert_status(500);
    assert_eq!(
        fake.take(),
        sent_by_php_without_body("POST json sentry-probe guest", &[])
    );

    let (_, token) = PersonalAccessToken::issue(&user, "probe", vec!["api:read".to_owned()], None).await?;
    from_browser(app.get("/api/v1/sentry-probe/42"), None)
        .header("accept", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .await
        .assert_status(500);
    assert_eq!(fake.take(), sent_by_php("GET api/v1/sentry-probe", &ids));

    Ok(())
}

#[laravel::test(app = with_sentry)]
async fn sentry_gets_the_scope_php_gives_each_job(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let user = reader().await?;
    let connection = create!(BankingConnection::factory()
        .api_key_provider(BankingProvider::Binance)
        .awaiting_mapping() { user_id: user.id })
    .await?;
    let import = create!(Import::factory() { user_id: user.id }).await?;
    let ids = [
        ("<user>", user.id.to_string()),
        ("<connection>", connection.id.to_string()),
        ("<import>", import.id.to_string()),
    ];

    sync(connection).dispatch().await?;
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;
    UndoImportJob { import: import.clone() }.dispatch().await?;
    CategorizeImportedTransactionsJob { import }.dispatch().await?;
    let mut expected = Vec::new();
    for job in [
        "SyncBankingConnectionJob",
        "ProcessFullImportJob",
        "UndoImportJob",
        "CategorizeImportedTransactionsJob",
    ] {
        expected.extend(sent_by_php(&format!("job {job}"), &ids));
    }

    app.command("queue:work database --queue=default,ai --stop-when-empty")
        .await
        .assert_successful();

    // Events and lines travel in envelopes of their own, so only each kind keeps its order.
    let by_kind = |sent: Vec<Value>| -> (Vec<Value>, Vec<Value>) {
        sent.into_iter().partition(|item| item.get("event").is_some())
    };
    assert_eq!(by_kind(fake.take()), by_kind(expected));

    Ok(())
}

/// PHP's worker reports every failed attempt, not only the last, and a job doesn't start as the
/// user whose request queued it, whose email must not reach the `jobs` table either.
#[laravel::test(app = with_sentry)]
async fn each_failed_attempt_is_sent_without_the_user_who_queued_the_job(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let user = reader().await?;

    from_browser(app.get("/sentry-queue"), Some(&user)).await.assert_ok();
    let payload: String = db::table("jobs").value("payload").await?.expect("a queued job");
    assert!(!payload.contains(&user.email), "{payload}");

    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();

    let events = fake
        .take()
        .into_iter()
        .filter_map(|item| item.get("event").cloned())
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2, "{events:#?}");
    for event in events {
        assert_eq!(event["exceptions"], json!(["this attempt broke"]));
        assert_eq!(event["tags"], json!({ "probe": "yes" }));
        assert_eq!(event["user"], Value::Null);
        assert_eq!(event["request"], Value::Null);
    }

    Ok(())
}

/// `bootstrap/app.php` keeps out of Sentry the bank syncs that ran out of attempts.
#[laravel::test(app = with_sentry)]
async fn a_bank_sync_out_of_attempts_is_not_sent_but_another_job_is(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    assert_eq!(
        sent_by_php("MaxAttemptsExceededException bank sync", &[]),
        Vec::<Value>::new()
    );
    assert_eq!(sent_by_php("MaxAttemptsExceededException import", &[]).len(), 2);
    let connection = BankingConnection::factory().create().await?;
    let import = Import::factory().create().await?;

    sync(connection).dispatch().await?;
    UndoImportJob { import }.dispatch().await?;
    db::table("jobs").update(db::values! { attempts: 9 }).await?;
    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();

    let sent = fake.take();
    let errors = sent
        .iter()
        .filter_map(|item| item["event"]["exceptions"][0].as_str())
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{sent:#?}");
    assert!(errors[0].contains("UndoImportJob"), "{errors:?}");

    Ok(())
}

/// The connection records these itself, and PHP marks them `ShouldntReport`.
#[laravel::test(app = with_sentry)]
async fn what_the_bank_itself_fails_with_is_not_sent(_app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let message = || "the bank said no".to_owned();
    let outage = TransientFailure {
        message: message(),
        provider: None,
        status_code: None,
        provider_code: None,
        operation: None,
        response: None,
    };

    for (case, error) in [
        ("TransientBankingProviderException", BankingError::Transient(outage)),
        (
            "ExpiredBankingSessionException",
            BankingError::ExpiredSession(message()),
        ),
        (
            "InaccessibleBankAccountException",
            BankingError::InaccessibleAccount(message()),
        ),
        ("WrongTransactionsPeriodException", BankingError::WrongPeriod(message())),
    ] {
        laravel::report(error);
        assert_eq!(fake.take(), sent_by_php(case, &[]), "{case}");
    }
    laravel::report(BankingError::MissingPermission(message()));
    assert_eq!(fake.take().len(), 2, "an event and its line");

    Ok(())
}

/// Counted in the cache, so every worker shares the hour.
#[laravel::test(app = with_sentry)]
async fn our_credentials_refused_are_sent_once_an_hour_by_status_and_endpoint(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let refused = |status_code, operation: &str| {
        laravel::report(BankingError::AppAuthentication(AppAuthenticationFailure {
            status_code,
            operation: Some(operation.to_owned()),
            path: format!("/accounts/{{id}}/{operation}"),
            response: None,
        }));
    };
    // Sent from the background, each an event and its line: waits a little more for any left over.
    let sent = async || {
        tokio::time::sleep(Duration::from_millis(500)).await;
        fake.take().len() / 2
    };

    refused(401, "transactions");
    refused(401, "transactions");
    refused(403, "transactions");
    refused(401, "balances");
    assert_eq!(sent().await, 3);

    app.travel(59.minutes());
    refused(401, "transactions");
    assert_eq!(sent().await, 0);

    app.travel(2.minutes());
    refused(401, "transactions");
    assert_eq!(sent().await, 1);

    // What another process counted holds this one back too.
    rate_limit::hit("enablebanking-app-auth:500:balances", Limit::per_hour(1)).await?;
    refused(500, "balances");
    assert_eq!(sent().await, 0);

    Ok(())
}

#[laravel::test(app = with_sentry)]
async fn sentry_gets_the_log_lines_php_sends_it(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let user = reader().await?;
    let ids = [("<user>", user.id.to_string())];
    let tracker = ErrorTracker::default();
    let _connection = tracker.start(laravel::config().section::<Sentry>());
    let _logging = tracing::subscriber::set_default(tracing_subscriber::registry().with(tracker.logs("info")));

    for (who, user) in [("guest", None), ("user", Some(&user))] {
        from_browser(app.get("/sentry-logs/42"), user).await.assert_ok();

        assert_eq!(
            fake.take(),
            sent_by_php(&format!("GET sentry-logs {who}"), &ids),
            "{who}"
        );
    }

    Ok(())
}

#[laravel::test(app = with_sentry)]
async fn traces_carry_their_request_or_the_tags_of_their_job(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let _logging = tracing::subscriber::set_default(tracing_subscriber::registry().with(ErrorTracker::traces()));

    from_browser(app.get("/sentry-queue"), None).await.assert_ok();
    let sent = fake.take();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    let trace = &sent[0]["transaction"];
    assert_eq!(trace["contexts"]["trace"]["op"], "http.server");
    assert_eq!(trace["request"]["url"], "http://localhost/sentry-queue");
    assert_takes_memory(trace);

    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();
    let sent = fake.take();
    let jobs = sent
        .iter()
        .filter(|item| item["transaction"]["contexts"]["trace"]["op"] == "queue.process")
        .collect::<Vec<_>>();
    assert_eq!(jobs.len(), 2, "{sent:#?}");
    assert_eq!(jobs[0]["transaction"]["tags"]["probe"], "yes");
    assert_takes_memory(&jobs[0]["transaction"]);
    let others = sent.iter().filter(|item| item.get("event").is_none()).count();
    assert_eq!(others - jobs.len(), 2, "only the errors' log lines: {sent:#?}");

    Ok(())
}

#[laravel::test(app = with_sentry)]
async fn traces_carry_the_memory_their_request_took(app: Application) -> laravel::Result<()> {
    let fake = laravel::resolve::<FakeSentry>().await?;
    let _logging = tracing::subscriber::set_default(tracing_subscriber::registry().with(ErrorTracker::traces()));

    from_browser(app.get("/sentry-memory"), None).await.assert_ok();
    let sent = fake.take();
    let (allocated, peak) = memory(&sent[0]["transaction"]);
    assert!(allocated >= MEGABYTE as u64 * 3 / 2, "{allocated}");
    // Though the many polls before it each free what the SDK keeps for the span.
    assert!((MEGABYTE as u64..10 * MEGABYTE as u64).contains(&peak), "{peak}");

    Ok(())
}

/// The bytes a request or job allocated, and the most it held at once, which can't be more.
fn assert_takes_memory(trace: &Value) {
    let (allocated, peak) = memory(trace);
    assert!(peak > 0 && peak <= allocated, "{allocated} {peak}");
}

fn memory(trace: &Value) -> (u64, u64) {
    let data = &trace["contexts"]["trace"]["data"];

    (
        data["memory.allocated_bytes"].as_u64().expect("the bytes allocated"),
        data["memory.peak_bytes"].as_u64().expect("the peak"),
    )
}
