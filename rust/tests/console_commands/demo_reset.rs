//! `demo:reset` against PHP's, replaying `fixtures/demo-reset-by-php.json`: the same rows before,
//! the same day, the same configuration and options, and PHP's generator seeded the same way must
//! leave the same rows, as the fixture's own canonical queries read them, and print the same
//! lines. Then the cases PHP's `ResetDemoAccountCommandTest` and its siblings pin down.

// The replay sets config through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use std::collections::BTreeMap;

use app::models::{Bank, User};
use app::support::php_random::PhpRandom;
use app::support::sha256;
use laravel::db;
use laravel::hash;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::Deserialize;
use serde_json::{Map, Value};

const BYSTANDER: &str = "bystander@whisper.test";

/// The tables a case restores, in an order their foreign keys accept.
const TABLES: [&str; 19] = [
    "users",
    "spaces",
    "space_user",
    "user_settings",
    "banks",
    "categories",
    "labels",
    "accounts",
    "account_balances",
    "transactions",
    "label_transaction",
    "savings_goals",
    "automation_rules",
    "automation_rule_labels",
    "budgets",
    "budget_category",
    "budget_periods",
    "budget_transactions",
    "subscriptions",
];

/// The generated columns the dump of `select *` holds.
const GENERATED: [(&str, &str); 2] = [
    ("categories", "active_unique_marker"),
    ("categories", "parent_unique_marker"),
];

#[derive(Deserialize)]
struct Fixture {
    queries: BTreeMap<String, String>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    now: String,
    seed: u32,
    scenario: String,
    /// What `config([...])` set before the run.
    config: BTreeMap<String, Value>,
    /// The options, a list when there are none, as PHP encodes an empty array.
    options: Value,
    email: String,
    password: String,
    before: BTreeMap<String, Vec<Map<String, Value>>>,
    exit: u8,
    output: String,
    after: BTreeMap<String, BTreeMap<String, Reading>>,
}

/// What one canonical query read.
#[derive(Deserialize)]
struct Reading {
    count: usize,
    sha256: String,
    lines: Vec<String>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../fixtures/demo-reset-by-php.json")).expect("the fixture parses")
}

/// The accounts the PHP generator configures outside its scenarios, for the tests that don't
/// replay it.
fn configured_app() -> Application {
    app::testing::configure()
        .with_env("DEMO_ENABLED", "true")
        .with_env("DEMO_EMAIL", "demo@whisper.test")
        .with_env("DEMO_PASSWORD", "demo")
        .with_env("PRESS_EMAIL", "press@whisper.test")
        .with_env("PRESS_PASSWORD", "123456789")
        .with_env("REVIEW_EMAIL", "review@whisper.test")
        .with_env("REVIEW_PASSWORD", "review-secret")
        .create()
}

/// An application whose config each case sets as PHP's `config([...])` set it: an empty
/// environment variable reads as unset here, so only an override reaches PHP's empty credentials.
#[cfg(feature = "test-hooks")]
fn app_with_config_overrides() -> Application {
    app::test_hooks::create(app::testing::configure()).expect("the application starts")
}

/// The rows PHP had before the reset, under the same ids. A user's space points back at them, so
/// users go in without it and get it once the spaces are in.
async fn restore(before: &BTreeMap<String, Vec<Map<String, Value>>>) -> laravel::Result<()> {
    for table in TABLES.iter().rev() {
        query(format!("delete from {table}")).unprepared().await?;
    }
    for table in TABLES {
        let mut rows = before.get(table).cloned().unwrap_or_default();
        // Parents before their children.
        rows.sort_by_key(|row| !row.get("parent_id").is_none_or(Value::is_null));
        for mut row in rows {
            if table == "users" {
                row.insert("current_space_id".to_owned(), Value::Null);
            }
            // MySQL computes these from the others.
            row.retain(|column, _| !GENERATED.contains(&(table, column.as_str())));
            insert(table, &row).await?;
        }
    }
    for user in before.get("users").into_iter().flatten() {
        if let (Some(id), Some(space)) = (user["id"].as_str(), user["current_space_id"].as_str()) {
            query(format!(
                "update users set current_space_id = '{space}' where id = '{id}'"
            ))
            .unprepared()
            .await?;
        }
    }

    Ok(())
}

fn query(sql: String) -> db::Query<'static> {
    // Only the fixture's own table names, column names and ids go into the SQL.
    db::default_connection()
        .expect("a connection")
        .query(db::AssertSqlSafe(sql))
}

async fn insert(table: &str, row: &Map<String, Value>) -> laravel::Result<()> {
    let columns = row
        .keys()
        .map(|column| format!("`{column}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = vec!["?"; row.len()].join(", ");
    let mut statement = query(format!("insert into {table} ({columns}) values ({placeholders})"));
    for value in row.values() {
        statement = statement.bind(value.as_str().map(str::to_owned));
    }
    statement.insert().await?;

    Ok(())
}

/// What one of the fixture's queries reads for `email`: the lines, sorted bytewise.
async fn read(sql: &str, email: &str) -> laravel::Result<Vec<String>> {
    let mut statement = query(format!(
        "select cast(coalesce(json_arrayagg(line), json_array()) as char) from ({sql}) as reading"
    ));
    for _ in 0..sql.matches('?').count() {
        statement = statement.bind(email.to_owned());
    }
    let text: String = statement.scalar::<String>().await?.unwrap_or_else(|| "[]".to_owned());
    let mut lines: Vec<String> = serde_json::from_str(&text)?;
    lines.sort();

    Ok(lines)
}

/// The output with the per-budget lines under "Assigned N transactions to budgets" sorted: PHP
/// prints each budget as it first meets it, walking the transactions without an `ORDER BY`, so
/// their order is whichever index MySQL's planner picks.
fn budget_lines_sorted(output: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut budgets: Vec<String> = Vec::new();
    let mut in_assigned = false;
    for line in output.lines() {
        if in_assigned && line.starts_with("    - ") {
            budgets.push(line.to_owned());
            continue;
        }
        budgets.sort();
        lines.append(&mut budgets);
        in_assigned = line.starts_with("  Assigned ");
        lines.push(line.to_owned());
    }
    budgets.sort();
    lines.append(&mut budgets);

    lines
}

/// `demo:reset` with the case's options, as the command line reads them.
fn command_line(options: &Value) -> String {
    let mut line = "demo:reset".to_owned();
    for (option, value) in options.as_object().into_iter().flatten() {
        match value {
            Value::Bool(true) => line.push_str(&format!(" {option}")),
            Value::String(text) => line.push_str(&format!(" {option}={text}")),
            _ => {}
        }
    }

    line
}

/// Every case of the fixture, on its own config, rows, day and seed.
#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_resets_match_php_over_random_accounts_days_and_seeds(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let state = laravel::resolve::<app::test_hooks::TestState>().await?;

    for case in &fixture.cases {
        let context = format!("{} on {} (seed {})", case.scenario, case.now, case.seed);
        let change = state.set_config(case.config.clone());
        assert!(
            change.ignored.is_empty(),
            "{context}: unread config {:?}",
            change.ignored
        );
        restore(&case.before).await?;
        app.travel_to(format!("{}Z", case.now.replace(' ', "T")).parse::<Timestamp>()?);
        app.swap(PhpRandom::seeded(case.seed));
        let _queue = queue::fake();

        let result = app.command(&command_line(&case.options)).await;
        result.assert_exit_code(case.exit);
        assert_eq!(
            budget_lines_sorted(result.output()),
            budget_lines_sorted(&case.output),
            "{context}: the output"
        );

        for (who, email) in [("user", case.email.as_str()), ("bystander", BYSTANDER)] {
            for (name, sql) in &fixture.queries {
                let expected = &case.after[who][name];
                let lines = read(sql, email).await?;
                let shown = &lines[..lines.len().min(expected.lines.len())];
                if let Some((index, (rust, php))) = shown
                    .iter()
                    .zip(&expected.lines)
                    .enumerate()
                    .find(|(_, (rust, php))| rust != php)
                {
                    panic!("{context}: {who}'s {name}, line {index}:\n  rust {rust}\n  php  {php}");
                }
                assert_eq!(lines.len(), expected.count, "{context}: {who}'s {name}, how many");
                assert_eq!(sha256(lines.join("\n")), expected.sha256, "{context}: {who}'s {name}");
            }
        }

        if case.exit == 0 && case.scenario != "demo-disabled" {
            let user = User::query()
                .filter(User::email.eq(case.email.as_str()))
                .first()
                .await?
                .expect("the seeded user");
            assert!(
                hash::check(&case.password, &user.password).await,
                "{context}: the password"
            );
        }
    }

    Ok(())
}

/// A database whose bank catalogue was never synced: PHP builds the bank with its factory, whose
/// Faker draws from the same generator, so this path can't be replayed draw for draw.
#[laravel::test(app = configured_app)]
async fn a_missing_bank_is_created_with_its_shipped_logo(app: Application) -> laravel::Result<()> {
    app.swap(PhpRandom::seeded(7));
    let _queue = queue::fake();

    app.command("demo:reset").await.assert_successful();

    for (name, logo) in [
        ("BBVA", Some("/images/banks/logos/bbva.png")),
        ("ING Direct", Some("/images/banks/logos/ing.png")),
        ("Indexa Capital", Some("/images/banks/logos/indexa-capital.jpg")),
        ("Binance", None),
    ] {
        let banks = Bank::query().filter(Bank::name.eq(name)).get().await?;
        assert_eq!(banks.len(), 1, "{name}");
        assert_eq!(banks[0].logo.as_deref(), logo, "{name}");
        assert_eq!(banks[0].user_id, None, "{name}");
    }

    Ok(())
}

/// A reseed keeps the user row, so every OAuth connection and token hanging off it survives.
#[laravel::test(app = configured_app)]
async fn a_reseed_keeps_the_user_row(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = create!(User::factory() { email: "press@whisper.test" }).await?;

    app.command("demo:reset --press").await.assert_successful();
    app.command("demo:reset --press").await.assert_successful();

    let users = User::query().filter(User::email.eq("press@whisper.test")).get().await?;
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].id, user.id);
    assert_eq!(users[0].name, "Marta Ruiz Ferrer");

    Ok(())
}
