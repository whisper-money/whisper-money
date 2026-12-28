//! The bank commands against PHP, replaying `fixtures/bank-commands-by-php.json`: from the same rows
//! and provider answers, `banking:cancel-free-enablebanking`, `banking:disconnect`, `banks:check-logos`
//! and `banks:sync-institutions` must print the same, ask for the same, leave the same rows (or file)
//! and send the same mails. Then the refusal of `banks:sync-institutions` to write a catalogue that
//! lost most of its banks, which depends on the committed one (`tests/Feature/IntegrationsPageTest.php`).

// The replay sets config through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use app::mail::banking::{BrokenBankLogosReportEmail, EnableBankingConnectionsCancelledEmail};
use app::models::Bank;
use app::services::marketing::integrations_page::{CATALOGUE, committed_counts};
use app::support::{strings, url_parts};
use laravel::db;
use laravel::http::client as http;
use laravel::mail;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{self, provider_replay::compared, replay};

const FIXTURE: &str = include_str!("../fixtures/bank-commands-by-php.json");

fn app_with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[cfg(feature = "test-hooks")]
fn app_with_config_overrides() -> Application {
    app::testing::create()
}

fn app_away_from_the_repository() -> Application {
    app::testing::configure()
        .with_env("APP_BASE_PATH", "/nonexistent")
        .create()
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture parses")
}

fn cases<'a>(fixture: &'a Value, kind: &str) -> &'a Vec<Value> {
    fixture[kind].as_array().expect("cases")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

/// The provider and the logos' servers, answering by "METHOD url" as the case says and 404 otherwise.
fn answering(replies: &Value) -> http::HttpFake {
    let replies = replies.clone();
    http::fake().with("*", move |request: &http::Request| {
        match &replies[format!("{} {}", request.method(), request.url())] {
            Value::Null => http::FakeHandler::from(http::response().status(404)),
            Value::String(_) => http::failed_connection(),
            reply => {
                let status = u16::try_from(reply["status"].as_u64().expect("a status")).expect("a status");
                let mut response = http::response().status(status).body(text(&reply["body"]).to_owned());
                if let Some(content_type) = reply["type"].as_str() {
                    response = response.header("Content-Type", content_type);
                }
                response.into()
            }
        }
    })
}

fn asked(fake: &http::HttpFake) -> Vec<String> {
    fake.sent()
        .iter()
        .map(|request| format!("{} {}", request.method(), request.url()))
        .collect()
}

async fn starting_from(tables: &[&str], case: &Value) -> laravel::Result<()> {
    let mut sql: Vec<Value> = tables
        .iter()
        .map(|table| json!(format!("DELETE FROM {table}")))
        .collect();
    sql.extend(case["sql"].as_array().expect("inserts").iter().cloned());
    replay(&json!(sql)).await
}

/// The rows the fixture's `state_sql` lists, in the order of [`sorted`].
async fn state(sql: &Value) -> laravel::Result<Value> {
    let lines = db::default_connection()?
        .query(db::AssertSqlSafe(format!(
            "SELECT CAST(JSON_ARRAYAGG(line) AS CHAR) FROM ({}) AS state",
            text(sql)
        )))
        .scalar::<Option<String>>()
        .await?
        .flatten()
        .unwrap_or_else(|| "[]".to_owned());

    Ok(sorted(&serde_json::from_str(&lines)?))
}

fn sorted(lines: &Value) -> Value {
    let mut lines: Vec<&str> = lines.as_array().expect("lines").iter().map(text).collect();
    lines.sort_unstable();
    json!(lines)
}

/// The parts of a case every command records.
fn recorded(case: &Value) -> Value {
    let mut recorded = json!({});
    for key in ["exit", "output", "sent", "after", "mails", "file"] {
        if let Some(value) = case.get(key) {
            recorded[key] = if key == "after" { sorted(value) } else { value.clone() };
        }
    }
    recorded
}

fn assert_none(mismatches: &[String], count: usize) {
    assert!(count > 0, "the fixture has cases");
    assert!(
        mismatches.is_empty(),
        "{} of {count} cases differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

const CONNECTION_TABLES: [&str; 5] = [
    "account_balances",
    "transactions",
    "accounts",
    "banking_connections",
    "suppressed_email_addresses",
];

#[laravel::test(app = app_with_enable_banking)]
async fn cancelling_free_connections_does_what_php_does(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    app.travel_to("2026-11-30T18:00:00Z".parse::<Timestamp>()?);
    let mails = mail::fake();
    let mut mismatches = Vec::new();

    for (number, case) in cases(&fixture, "cancel").iter().enumerate() {
        starting_from(&CONNECTION_TABLES, case).await?;
        let http = answering(&case["replies"]);
        let already = mails.queued::<EnableBankingConnectionsCancelledEmail>().len();
        let result = app.command("banking:cancel-free-enablebanking").await;
        let sent: Vec<Value> = mails.queued::<EnableBankingConnectionsCancelledEmail>()[already..]
            .iter()
            .map(|mail| {
                let cancelled = mail.mailable();
                json!([
                    mail.to()[0].email(),
                    cancelled.user.id,
                    cancelled.removed_connections_count
                ])
            })
            .collect();
        let rust = json!({
            "exit": result.exit_code(),
            "output": result.output(),
            "sent": asked(&http),
            "after": state(&fixture["state_sql"]["connections"]).await?,
            "mails": sent,
        });
        compared(&format!("cancel {number}"), &rust, &recorded(case), &mut mismatches);
    }

    assert_none(&mismatches, cases(&fixture, "cancel").len());
    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn disconnecting_by_id_does_what_php_does(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    app.travel_to("2026-11-30T18:00:00Z".parse::<Timestamp>()?);
    let mut mismatches = Vec::new();

    for (number, case) in cases(&fixture, "disconnect").iter().enumerate() {
        starting_from(&CONNECTION_TABLES, case).await?;
        let http = answering(&case["replies"]);
        let delete = if case["delete"] == true {
            " --delete-accounts"
        } else {
            ""
        };
        let result = app
            .command(&format!("banking:disconnect \"{}\"{delete}", text(&case["ids"])))
            .await;
        let rust = json!({
            "exit": result.exit_code(),
            "output": result.output(),
            "sent": asked(&http),
            "after": state(&fixture["state_sql"]["connections"]).await?,
        });
        compared(&format!("disconnect {number}"), &rust, &recorded(case), &mut mismatches);
    }

    assert_none(&mismatches, cases(&fixture, "disconnect").len());
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn checking_the_logos_does_what_php_does(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let mails = mail::fake();
    let hooks = laravel::resolve::<app::test_hooks::TestState>().await?;
    let mut mismatches = Vec::new();

    for (number, case) in cases(&fixture, "logos").iter().enumerate() {
        starting_from(&["banks"], case).await?;
        hooks.set_config(serde_json::from_value(json!({ "app.admin_email": case["admins"] }))?);
        let http = answering(&case["replies"]);
        let agent = &fixture["logos_user_agent"];
        let already = mails.sent::<BrokenBankLogosReportEmail>().len();
        let result = app.command("banks:check-logos").await;
        let sent: Vec<Value> = mails.sent::<BrokenBankLogosReportEmail>()[already..]
            .iter()
            .map(|mail| {
                let admins: Vec<&str> = mail.to().iter().map(|address| address.email()).collect();
                json!([admins, mail.mailable().updated_banks])
            })
            .collect();
        for request in http.sent() {
            assert_eq!(json!(request.header("User-Agent")), *agent);
        }
        let rust = json!({
            "exit": result.exit_code(),
            "output": result.output(),
            "sent": asked(&http),
            "after": state(&fixture["state_sql"]["logos"]).await?,
            "mails": sent,
        });
        compared(&format!("logos {number}"), &rust, &recorded(case), &mut mismatches);
    }

    assert_none(&mismatches, cases(&fixture, "logos").len());
    Ok(())
}

/// Every country answering with its banks of `catalogue`, and none for the others.
fn listing(catalogue: &Value) -> http::HttpFake {
    let catalogue = catalogue.clone();
    http::fake().with("*", move |request: &http::Request| {
        let country = request
            .url()
            .split_once("country=")
            .map(|(_, rest)| rest.split('&').next().unwrap_or_default().to_owned())
            .expect("a country");
        let banks = catalogue.get(&country).cloned().unwrap_or(json!([]));
        http::response().json(json!({ "aspsps": banks }))
    })
}

fn in_repository(path: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path.trim_start_matches('/'))
}

#[laravel::test(app = app_with_enable_banking)]
async fn syncing_the_institutions_writes_what_php_writes(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    app.travel_to("2026-11-30T18:00:00Z".parse::<Timestamp>()?);
    let mut mismatches = Vec::new();

    for (number, case) in cases(&fixture, "institutions").iter().enumerate() {
        let http = listing(&case["catalogue"]);
        let path = text(&case["path"]);
        let result = app
            .command(&format!("banks:sync-institutions --path={path} --force"))
            .await;
        let file = std::fs::read_to_string(in_repository(path))?;
        std::fs::remove_file(in_repository(path))?;
        let rust = json!({
            "exit": result.exit_code(),
            "output": result.output(),
            "sent": asked(&http),
            "file": file,
        });
        compared(
            &format!("institutions {number}"),
            &rust,
            &recorded(case),
            &mut mismatches,
        );
    }

    assert_none(&mismatches, cases(&fixture, "institutions").len());
    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_catalogue_that_lost_most_of_its_banks_is_not_written_without_force(app: Application) -> laravel::Result<()> {
    let path = "storage/framework/testing/bank-commands-collapse.json";
    let committed: Value = serde_json::from_str(&std::fs::read_to_string(in_repository(CATALOGUE))?)?;
    let mut catalogue = committed["countries"].clone();
    for banks in catalogue.as_object_mut().expect("countries").values_mut() {
        for bank in banks.as_array_mut().expect("banks") {
            bank["country"] = json!("XX");
        }
    }
    let (country, before) = committed_counts()
        .into_iter()
        .find(|(_, count)| *count >= 5)
        .expect("a country with banks");
    let keeping = |count: usize| {
        let mut catalogue = catalogue.clone();
        catalogue[&country].as_array_mut().expect("banks").truncate(count);
        catalogue
    };
    let half = before.div_ceil(2);
    let _ = std::fs::remove_file(in_repository(path));

    let _http = listing(&keeping(half - 1));
    app.command(&format!("banks:sync-institutions --path={path}"))
        .await
        .assert_exit_code(1)
        .assert_output_contains(&format!(
            "Refusing to write: {country} went from {before} banks to {}.",
            half - 1
        ));
    assert!(!in_repository(path).exists());

    let _http = listing(&keeping(half));
    app.command(&format!("banks:sync-institutions --path={path}"))
        .await
        .assert_successful();
    assert!(in_repository(path).exists());
    std::fs::remove_file(in_repository(path))?;

    Ok(())
}

#[laravel::test(app = app_away_from_the_repository)]
async fn no_logo_is_cleared_when_the_public_folder_is_not_there(app: Application) -> laravel::Result<()> {
    let bank = create!(Bank::factory() { logo: Some("/images/banks/logos/bbva.png".to_owned()) }).await?;

    app.command("banks:check-logos").await.assert_failed();

    assert_eq!(
        bank.fresh().await?.expect("the bank").logo.as_deref(),
        Some("/images/banks/logos/bbva.png")
    );
    Ok(())
}

#[laravel::test]
async fn schedules_the_logo_check_weekly_and_the_free_users_sweep_at_month_end(
    app: Application,
) -> laravel::Result<()> {
    let output = app
        .command("schedule:list")
        .await
        .assert_successful()
        .output()
        .to_owned();

    for (command, expression) in [
        ("banks:check-logos", "0 0 * * 0"),
        ("banking:cancel-free-enablebanking", "0 18 L * *"),
    ] {
        let entry = output.lines().find(|line| line.starts_with(command));
        assert!(
            entry.is_some_and(|line| line.contains(expression)),
            "{command} at {expression}: {output}"
        );
    }

    Ok(())
}

#[test]
fn urls_are_valid_when_php_says_so() {
    let fixture = fixture();
    let wrong: Vec<&Value> = cases(&fixture, "urls")
        .iter()
        .filter(|case| url_parts::is_valid(text(&case[0])) != (case[1] == true))
        .collect();

    assert!(wrong.is_empty(), "{} differ: {wrong:?}", wrong.len());
}

#[test]
fn names_sort_naturally_as_php_sorts_them() {
    for case in cases(&fixture(), "sorted") {
        let mut names: Vec<&str> = case[0].as_array().expect("names").iter().map(text).collect();
        names.sort_by(|left, right| strings::natural_case_cmp(left, right));
        assert_eq!(json!(names), case[1], "sorting {}", case[0]);
    }
}
