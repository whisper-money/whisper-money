//! What the cross-checks against PHP share: replaying the rows a fixture generator left, and
//! pointing at where two payloads part; and the Chromium the cards are drawn with.

#![allow(dead_code, reason = "each test binary uses its own share of the helpers")]

pub mod chromium;
pub mod drip_replay;
pub mod logs;
pub mod provider_replay;
pub mod stripe_replay;

use std::collections::HashMap;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use laravel::config::database::Database;
use laravel::config::mail::{Mail, MailerConfig};
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::Timeout;
use laravel::mail::{Email, SentMessage, Transport};
use laravel::process::{self, FakeResult, Invocation};
use laravel::task;
use laravel::time::ToSpan;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use serde_json::{Value, json};

/// Every query run from now on, as SQL: `DB::enableQueryLog()`.
pub struct QueryLog(Arc<Mutex<Vec<String>>>);

impl QueryLog {
    pub fn start() -> Self {
        let queries = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&queries);
        db::listen(move |query| {
            if let Ok(mut log) = log.lock() {
                log.push(query.sql.clone());
            }
        });

        Self(queries)
    }

    /// The queries run since the last call.
    pub fn take(&self) -> Vec<String> {
        self.0
            .lock()
            .map(|mut queries| std::mem::take(&mut *queries))
            .unwrap_or_default()
    }
}

/// Fails every query from now on whose SQL `matches`, as a deadlock or a lost connection would.
///
/// # Panics
///
/// Panics when the application has no default connection.
pub fn fail_queries(matches: impl Fn(&str) -> bool + Send + Sync + 'static) {
    db::default_connection()
        .expect("a default connection")
        .before_executing(move |query| {
            if matches(&query.sql) {
                return Err(laravel::Error::msg("the database gave up on this query"));
            }

            Ok(())
        });
}

/// The application with a request limit of a fifth of a second instead of a minute, for [`during_a_backup`].
pub fn with_a_short_request_limit(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_middleware(|middleware, _| {
        middleware.replace(Timeout::after(200.milliseconds()));
    })
}

/// What `request` answers while another session keeps `table` from being written for longer than
/// [`with_a_short_request_limit`] allows, as a `mysqldump` that locks the tables does.
///
/// # Errors
///
/// Fails when the table can't be locked or released.
pub async fn during_a_backup<T>(table: &str, request: impl IntoFuture<Output = T>) -> laravel::Result<T> {
    let connection = db::default_connection()?;
    let copy: String = connection
        .query("SELECT DATABASE()")
        .scalar()
        .await?
        .expect("the test's database");
    // A session of its own: `LOCK TABLES` commits the transaction it is run in, and a test runs in one.
    let settings = laravel::config().section::<Database>().connections[connection.name()].clone();
    let mut backup = db::manager().connect(settings)?.begin().await?;
    backup
        .query(db::AssertSqlSafe(format!("LOCK TABLES {copy}.{table} READ")))
        .unprepared()
        .await?;

    let held = Duration::from_secs(1);
    let started = Instant::now();
    let ((answer, waited), released) = task::join!(
        async {
            let answer = request.await;
            (answer, started.elapsed())
        },
        async {
            task::sleep(held).await;
            backup.query("UNLOCK TABLES").unprepared().await
        }
    );
    released?;
    assert!(waited >= held, "answered while `{table}` was locked, after {waited:?}");

    Ok(answer)
}

#[derive(Clone)]
struct RefusingMailer;

impl Transport for RefusingMailer {
    async fn send(&self, _email: &Email) -> laravel::Result<SentMessage> {
        Err(laravel::Error::msg("SES said no"))
    }
}

/// The application with a mailer that turns every send down.
pub fn with_a_refusing_mailer(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder
        .with_config(|config, _| {
            let mail = config.section_mut::<Mail>();
            mail.add_mailer("refusing", MailerConfig::custom("refusing"));
            mail.default = "refusing".to_owned();
        })
        .with_services(|app| {
            app.mail()
                .extend("refusing", |_app, _mailer| async move { Ok(RefusingMailer) });
        })
}

/// Inserts a scenario's rows as PHP left them. Rates are shared by every user: each scenario
/// brings its own.
///
/// # Errors
///
/// Fails when an insert fails.
pub async fn replay(statements: &Value) -> laravel::Result<()> {
    let mut sql = String::from("SET FOREIGN_KEY_CHECKS=0;DELETE FROM exchange_rates;");
    for statement in statements.as_array().expect("inserts") {
        sql.push_str(statement.as_str().expect("an insert"));
        sql.push(';');
    }
    sql.push_str("SET FOREIGN_KEY_CHECKS=1;");
    db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .unprepared()
        .await?;

    Ok(())
}

/// `json_encode` writes a float without a fraction as an integer: `1.000` is `1`.
pub fn whole_floats_as_integers(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(whole_floats_as_integers),
        Value::Object(fields) => fields.values_mut().for_each(whole_floats_as_integers),
        Value::Number(number) if number.is_f64() => {
            let float = number.as_f64().unwrap_or_default();
            if float.fract() == 0.0 {
                #[allow(clippy::cast_possible_truncation, reason = "a confidence, at most 1")]
                let whole = float as i64;
                *value = json!(whole);
            }
        }
        _ => {}
    }
}

/// The first place two values differ, as a path.
pub fn first_difference(path: &str, rust: &Value, recorded: &Value) -> Option<String> {
    match (rust, recorded) {
        (Value::Object(rust), Value::Object(recorded)) => {
            for key in rust.keys().chain(recorded.keys()) {
                let (left, right) = (
                    rust.get(key).unwrap_or(&Value::Null),
                    recorded.get(key).unwrap_or(&Value::Null),
                );
                if rust.contains_key(key) != recorded.contains_key(key) {
                    return Some(format!(
                        "{path}.{key}: only in {}",
                        if rust.contains_key(key) { "rust" } else { "php" }
                    ));
                }
                if let Some(found) = first_difference(&format!("{path}.{key}"), left, right) {
                    return Some(found);
                }
            }
            None
        }
        (Value::Array(rust), Value::Array(recorded)) if rust.len() == recorded.len() => rust
            .iter()
            .zip(recorded)
            .enumerate()
            .find_map(|(index, (left, right))| first_difference(&format!("{path}[{index}]"), left, right)),
        _ if rust == recorded => None,
        // Two long texts: from a little before the first character they part on.
        (Value::String(rust), Value::String(recorded)) => {
            let at = rust
                .chars()
                .zip(recorded.chars())
                .take_while(|(left, right)| left == right)
                .count();
            let shown = |text: &str| text.chars().skip(at.saturating_sub(60)).take(240).collect::<String>();
            Some(format!(
                "{path} (from character {at}): rust {:?} php {:?}",
                shown(rust),
                shown(recorded)
            ))
        }
        _ => {
            let shown = |value: &Value| value.to_string().chars().take(300).collect::<String>();
            Some(format!("{path}: rust {} php {}", shown(rust), shown(recorded)))
        }
    }
}

/// A throwaway RSA key for signing Enable Banking's JWT in tests, generated once per test binary
/// rather than committed: nothing but the faked HTTP layer ever sees the signature.
pub fn enable_banking_key() -> &'static str {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    PATH.get_or_init(|| {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&directory).expect("the target directory");
        let path = directory.join(format!("enablebanking-test-key-{}.pem", std::process::id()));
        let status = std::process::Command::new("openssl")
            .args([
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
                "-out",
            ])
            .arg(&path)
            .stderr(std::process::Stdio::null())
            .status()
            .expect("openssl generates the test key");
        assert!(status.success(), "openssl generates the test key");
        path.to_string_lossy().into_owned()
    })
}

/// `testEcPrivateKey()`: a throwaway P-256 key in PKCS#8 PEM, as `openssl_pkey_export()` writes it.
pub fn test_ec_private_key() -> String {
    let der =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).expect("a generated key");
    let body = STANDARD.encode(der.as_ref());
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|chunk| std::str::from_utf8(chunk).expect("base64 is ASCII"))
        .collect();

    format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        lines.join("\n")
    )
}

/// The app's configuration with Enable Banking set up against a throwaway key, whose path, as
/// PHP's, is read under the repository root.
pub fn with_enable_banking(
    builder: laravel::foundation::ApplicationBuilder,
) -> laravel::foundation::ApplicationBuilder {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the repository");
    let relative = std::path::Path::new(enable_banking_key())
        .strip_prefix(repository)
        .expect("the key is in the repository");
    let relative: &'static str = Box::leak(relative.to_string_lossy().into_owned().into_boxed_str());

    builder
        .with_env("ENABLEBANKING_APP_ID", "test-app-id")
        .with_env("ENABLEBANKING_PRIVATE_KEY_PATH", relative)
        .with_env("ENABLEBANKING_REDIRECT_URL", "https://example.com/callback")
}

/// A folder that stands for the PHP app's root with nothing built in it: a link to everything but
/// `public`. The caller removes it.
///
/// # Panics
///
/// When it can't be written.
pub fn root_without_a_build() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("the root");
    let base = std::env::temp_dir().join(format!("wm-root-{}", laravel::str::uuid()));
    std::fs::create_dir_all(base.join("public")).expect("a folder");
    for entry in std::fs::read_dir(&root).expect("the root").flatten() {
        if entry.file_name() != "public" {
            symlink(entry.path(), base.join(entry.file_name())).expect("a link");
        }
    }

    base
}

/// A file of the repository, by its path from the root.
///
/// # Panics
///
/// When it can't be read.
pub fn repository_file(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// What PHP said of the sources of `widget-compiler.json`, and what Bun printed for each.
///
/// # Panics
///
/// When the fixture can't be read.
pub fn widget_sources() -> Value {
    serde_json::from_str(include_str!("../fixtures/widget-compiler.json")).expect("the fixture")
}

/// Bun compiling every source it is given, for the tests that are about something else.
///
/// # Panics
///
/// Never: the answer is JSON.
pub fn bun_accepting_everything() -> process::ProcessFake {
    process::fake().with(
        "*",
        process::result()
            .output(json!({ "ok": true, "js": "export default function t(){}", "errors": [] }).to_string()),
    )
}

/// Bun, printing for each source of `compiled` what it printed for PHP: `[{source, output, exit_code}]`.
///
/// # Panics
///
/// When the list isn't one, or the source isn't in it.
pub fn bun(compiled: &Value) -> impl Fn(&Invocation) -> FakeResult + Send + Sync + 'static {
    let outputs: HashMap<String, (String, i32)> = compiled
        .as_array()
        .expect("the compiled sources")
        .iter()
        .map(|entry| {
            (
                entry["source"].as_str().expect("a source").to_owned(),
                (
                    entry["output"].as_str().expect("an output").to_owned(),
                    i32::try_from(entry["exit_code"].as_i64().expect("an exit code")).expect("an exit code"),
                ),
            )
        })
        .collect();

    move |invocation| {
        let input: Value = serde_json::from_slice(invocation.input().expect("the source")).expect("JSON");
        let (output, exit_code) = outputs
            .get(input["source"].as_str().expect("a source"))
            .expect("a source PHP compiled");

        process::result().output(output.clone()).exit_code(*exit_code)
    }
}
