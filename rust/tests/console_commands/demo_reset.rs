//! `demo:reset` against PHP's, replaying `fixtures/demo-reset.json`: the same rows before,
//! the same day, the same configuration and options, and PHP's generator seeded the same way must
//! leave the same rows, as the fixture's own canonical queries read them, and print the same
//! lines. Then the cases PHP's `ResetDemoAccountCommandTest` and its siblings pin down.

// The replay sets config through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use std::collections::BTreeMap;

use app::models::{Bank, User};
use app::support::mersenne_twister::RandomSource;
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
    serde_json::from_str(include_str!("../fixtures/demo-reset.json")).expect("the fixture parses")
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
    app::testing::create()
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
async fn the_resets_match_the_recording_over_random_accounts_days_and_seeds(app: Application) -> laravel::Result<()> {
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
        app.swap(RandomSource::seeded(case.seed));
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
                if let Some((index, (rust, recorded))) = shown
                    .iter()
                    .zip(&expected.lines)
                    .enumerate()
                    .find(|(_, (rust, recorded))| rust != recorded)
                {
                    panic!("{context}: {who}'s {name}, line {index}:\n  rust {rust}\n  php  {recorded}");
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
    app.swap(RandomSource::seeded(7));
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

// PHP's `ResetDemoAccountCommandTest`, `ResetPressAccountCommandTest` and
// `ResetReviewAccountCommandTest`, which run the command in process, so they can't reach this one.

/// Sets PHP config keys as the PHP tests' `config([...])` does.
#[cfg(feature = "test-hooks")]
async fn set_config(values: Value) -> laravel::Result<()> {
    let values: BTreeMap<String, Value> = serde_json::from_value(values)?;
    let change = laravel::resolve::<app::test_hooks::TestState>()
        .await?
        .set_config(values);
    assert!(change.ignored.is_empty(), "unread config {:?}", change.ignored);

    Ok(())
}

/// The first column of the first row `sql` reads, with `email` bound to every `?`.
async fn number(sql: &str, email: &str) -> laravel::Result<i64> {
    let mut statement = query(sql.to_owned());
    for _ in 0..sql.matches('?').count() {
        statement = statement.bind(email.to_owned());
    }

    Ok(statement.scalar::<i64>().await?.unwrap_or_default())
}

async fn user_exists(email: &str) -> laravel::Result<bool> {
    Ok(number("select count(*) from users where email = ?", email).await? > 0)
}

/// `count(*)` of the user's rows in `table`, narrowed by `condition`.
async fn owned(table: &str, condition: &str, email: &str) -> laravel::Result<i64> {
    number(
        &format!(
            "select count(*) from {table} where user_id = (select id from users where email = ?) and ({condition})"
        ),
        email,
    )
    .await
}

const DEMO: &str = "demo@whisper.money";
const PRESS: &str = "prensa@whisper.money";
const REVIEWER: &str = "openai-review@whisper.money";

#[cfg(feature = "test-hooks")]
async fn demo_config() -> laravel::Result<()> {
    set_config(serde_json::json!({
        "app.demo.enabled": true,
        "app.demo.email": DEMO,
        "app.demo.password": "demo",
        "app.press.email": PRESS,
        "app.press.password": "123456789",
        "app.review.email": REVIEWER,
        "app.review.password": "secret-review-password",
    }))
    .await
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn a_disabled_demo_creates_no_account(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    set_config(serde_json::json!({ "app.demo.enabled": false })).await?;

    app.command("demo:reset").await.assert_successful();

    assert!(!user_exists(DEMO).await?);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn an_unconfigured_demo_email_fails(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    set_config(serde_json::json!({ "app.demo.email": null })).await?;

    app.command("demo:reset").await.assert_failed();
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_demo_account_gets_its_accounts_transactions_and_categories(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    let _queue = queue::fake();

    app.command("demo:reset").await.assert_successful();

    assert_eq!(
        number(
            "select count(*) from users where email = ? and email_verified_at is not null",
            DEMO
        )
        .await?,
        1
    );
    assert_eq!(owned("accounts", "true", DEMO).await?, 6);
    assert!(owned("transactions", "true", DEMO).await? > 2000);
    assert_eq!(owned("categories", "true", DEMO).await?, 65);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn an_unverified_demo_user_is_verified(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    let _queue = queue::fake();
    create!(User::factory() { email: DEMO, email_verified_at: None }).await?;

    app.command("demo:reset").await.assert_successful();

    assert_eq!(
        number(
            "select count(*) from users where email = ? and email_verified_at is not null",
            DEMO
        )
        .await?,
        1
    );
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn an_email_without_a_password_fails(app: Application) -> laravel::Result<()> {
    demo_config().await?;

    app.command(&format!("demo:reset --email={REVIEWER}"))
        .await
        .assert_failed();

    assert!(!user_exists(REVIEWER).await?);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn a_named_account_is_subscribed_and_partly_imported(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    let _queue = queue::fake();

    app.command(&format!(
        "demo:reset --email={REVIEWER} --password=secret-review-password --imported"
    ))
    .await
    .assert_successful();

    assert_eq!(
        owned("subscriptions", "stripe_id like 'sub_demo_%'", REVIEWER).await?,
        1
    );
    assert!(owned("transactions", "source = 'manually_created'", REVIEWER).await? > 0);
    assert!(owned("transactions", "source <> 'manually_created'", REVIEWER).await? > 0);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn a_named_account_gets_its_own_subscription_beside_the_demo(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    let _queue = queue::fake();

    app.command("demo:reset").await.assert_successful();
    app.command(&format!(
        "demo:reset --email={REVIEWER} --password=secret-review-password"
    ))
    .await
    .assert_successful();

    assert_eq!(owned("subscriptions", "true", DEMO).await?, 1);
    assert_eq!(owned("subscriptions", "true", REVIEWER).await?, 1);
    // Each its own, not the demo's reused.
    let distinct = query(
        "select count(distinct stripe_id) from subscriptions where user_id in (select id from users where email in (?, ?))"
            .to_owned(),
    )
    .bind(DEMO.to_owned())
    .bind(REVIEWER.to_owned())
    .scalar::<i64>()
    .await?;
    assert_eq!(distinct, Some(2));
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn an_unconfigured_press_account_fails_whatever_the_demo_switch(app: Application) -> laravel::Result<()> {
    for (missing, demo_enabled) in [
        (serde_json::json!({ "app.press.email": null }), true),
        (serde_json::json!({ "app.press.password": null }), true),
        (serde_json::json!({ "app.press.password": "" }), true),
        (serde_json::json!({ "app.press.password": null }), false),
    ] {
        demo_config().await?;
        set_config(serde_json::json!({ "app.demo.enabled": demo_enabled })).await?;
        set_config(missing).await?;

        let output = app
            .command("demo:reset --press")
            .await
            .assert_failed()
            .output()
            .to_owned();
        assert!(output.contains("PRESS_PASSWORD"), "{output}");

        assert!(!user_exists(PRESS).await?);
    }
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_press_account_is_spanish_complete_and_survives_a_reseed(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    let _queue = queue::fake();
    // The 1st, before any generated time of day: the worst case for "this month isn't empty".
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
        .date();
    app.travel_to(format!("{}T03:00:00Z", today.first_of_month()).parse::<Timestamp>()?);

    app.command("demo:reset --press").await.assert_successful();

    let user = User::query()
        .filter(User::email.eq(PRESS))
        .first()
        .await?
        .expect("the press account");
    assert_eq!(user.name, "Marta Ruiz Ferrer");
    assert_eq!(
        number(
            "select count(*) from users where email = ? and locale = 'es' and currency_code = 'EUR' \
             and email_verified_at is not null and onboarded_at is not null",
            PRESS,
        )
        .await?,
        1
    );
    assert_eq!(owned("subscriptions", "stripe_id like 'sub_press_%'", PRESS).await?, 1);
    assert_eq!(owned("categories", "name = 'Supermercado'", PRESS).await?, 1);

    let transactions = owned("transactions", "true", PRESS).await?;
    assert!(transactions > 800);
    assert!(owned("transactions", "description = 'Mercadona'", PRESS).await? > 0);
    assert_eq!(
        owned("transactions", "currency_code = 'EUR'", PRESS).await?,
        transactions
    );
    assert!(
        owned(
            "transactions",
            "transaction_date >= date_format(utc_date(), '%Y-%m-01')",
            PRESS
        )
        .await?
            > 0
    );

    for account_type in ["loan", "real_estate", "credit_card"] {
        assert!(
            owned("accounts", &format!("type = '{account_type}'"), PRESS).await? > 0,
            "{account_type}"
        );
    }
    for (account_type, detail) in [("loan", "loan_details"), ("real_estate", "real_estate_details")] {
        let mine = format!(
            "account_id in (select id from accounts where type = '{account_type}' and user_id = (select id from users where email = ?))"
        );
        assert_eq!(
            number(&format!("select count(*) from {detail} where {mine}"), PRESS).await?,
            1,
            "{detail}"
        );
        assert!(
            number(&format!("select count(*) from account_balances where {mine}"), PRESS).await? > 0,
            "{account_type} balances"
        );
    }

    let budget = "budget_id = (select id from budgets where name = 'Compra del mes' and user_id = (select id from users where email = ?))";
    assert_eq!(
        number(&format!("select count(*) from budget_category where {budget}"), PRESS).await?,
        1
    );
    assert_eq!(
        number(
            &format!(
                "select count(*) from budget_periods where {budget} and utc_date() between start_date and end_date"
            ),
            PRESS
        )
        .await?,
        1
    );
    assert!(
        number(
            &format!("select count(*) from budget_transactions where budget_period_id in (select id from budget_periods where {budget})"),
            PRESS
        )
        .await?
            > 0
    );
    assert_eq!(
        owned("budgets", "name = 'Compra del mes' and notify_on_over_limit = 0", PRESS).await?,
        1
    );
    assert_eq!(
        owned(
            "user_settings",
            "notify_on_inactive_no_bank = 0 and notify_on_bank_transactions_synced = 0 \
             and include_loans_in_net_worth_chart = 1 and include_real_estate_in_net_worth_chart = 1",
            PRESS
        )
        .await?,
        1
    );

    app.command("demo:reset --press").await.assert_successful();

    let reseeded = User::query().filter(User::email.eq(PRESS)).get().await?;
    assert_eq!(reseeded.len(), 1);
    assert_eq!(reseeded[0].id, user.id);
    assert_eq!(owned("subscriptions", "true", PRESS).await?, 1);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_press_history_is_matched_by_a_rule_on_its_savings_account(app: Application) -> laravel::Result<()> {
    use app::models::{Account, AutomationRule};
    use app::services::automation_rules::{Rule, applier};

    demo_config().await?;
    let _queue = queue::fake();

    app.command("demo:reset --press").await.assert_successful();

    let user = User::query()
        .filter(User::email.eq(PRESS))
        .first()
        .await?
        .expect("the press account");
    let savings = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::r#type.eq(app::enums::AccountType::Savings))
        .first()
        .await?
        .expect("a savings account");
    let on_savings = query(format!(
        "select count(*) from transactions where account_id = '{}'",
        savings.id
    ))
    .scalar::<i64>()
    .await?
    .unwrap_or_default();
    assert!(on_savings > 0);

    let rule = create!(AutomationRule::factory() {
        user_id: user.id,
        title: "Todo el ahorro",
        priority: 0,
        rules_json: serde_json::json!({ "==": [{ "var": "account_name" }, savings.name] }),
        action_category_id: None,
    })
    .await?;
    let matches = applier::matching_ids(&Rule::new(rule), false, None).await?;
    assert_eq!(i64::try_from(matches.len())?, on_savings);

    // No seeded bank may point at a third-party CDN that can go dark.
    assert_eq!(
        number(
            "select count(*) from banks where logo is not null and logo not like '/images/banks/logos/%' \
             and id in (select bank_id from accounts where user_id = (select id from users where email = ?))",
            PRESS
        )
        .await?,
        0
    );
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn a_reseed_leaves_no_orphaned_savings_goal(app: Application) -> laravel::Result<()> {
    use app::models::Label;

    demo_config().await?;
    let _queue = queue::fake();
    app.command("demo:reset --press").await.assert_successful();
    let user = User::query()
        .filter(User::email.eq(PRESS))
        .first()
        .await?
        .expect("the press account");
    let label = create!(Label::factory() { user_id: user.id, name: "Moto" }).await?;
    query(format!(
        "insert into savings_goals (id, user_id, label_id, name, kind, target_amount, initial_amount, created_at, updated_at) \
         values (uuid(), '{}', '{}', 'Moto', 'one_off', 1700000, 0, now(), now())",
        user.id, label.id
    ))
    .unprepared()
    .await?;

    app.command("demo:reset --press").await.assert_successful();

    assert_eq!(owned("savings_goals", "true", PRESS).await?, 0);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn an_unconfigured_reviewer_password_fails_whatever_the_demo_switch(app: Application) -> laravel::Result<()> {
    for demo_enabled in [true, false] {
        demo_config().await?;
        set_config(serde_json::json!({ "app.review.password": null, "app.demo.enabled": demo_enabled })).await?;

        app.command("demo:reset --review").await.assert_failed();

        assert!(!user_exists(REVIEWER).await?);
    }
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_reviewer_account_has_what_the_stored_cases_ask_about(app: Application) -> laravel::Result<()> {
    demo_config().await?;
    let _queue = queue::fake();
    // The production reviewer account is on the Spanish locale.
    let existing = create!(User::factory() { email: REVIEWER, locale: Some("es".to_owned()) }).await?;

    app.command("demo:reset --review").await.assert_successful();

    let users = User::query().filter(User::email.eq(REVIEWER)).get().await?;
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].id, existing.id);
    assert_eq!(
        number(
            "select count(*) from users where email = ? and locale = 'en' and currency_code = 'EUR'",
            REVIEWER
        )
        .await?,
        1
    );
    assert_eq!(
        owned("subscriptions", "stripe_id like 'sub_demo_%'", REVIEWER).await?,
        1
    );
    assert_eq!(owned("transactions", "currency_code <> 'EUR'", REVIEWER).await?, 0);

    assert_eq!(owned("categories", "name = 'Groceries'", REVIEWER).await?, 1);
    assert!(
        owned(
            "transactions",
            "transaction_date >= date_format(utc_date(), '%Y-%m-01')",
            REVIEWER
        )
        .await?
            > 0
    );
    assert!(
        owned(
            "transactions",
            "transaction_date >= date_format(utc_date() - interval 1 month, '%Y-%m-01') \
             and transaction_date < date_format(utc_date(), '%Y-%m-01')",
            REVIEWER
        )
        .await?
            > 0
    );

    let misfiled = owned(
        "transactions",
        "description = 'Uber Ride' and category_id = (select id from categories where name = 'Shopping' \
         and user_id = transactions.user_id)",
        REVIEWER,
    )
    .await?;
    assert!((1..=6).contains(&misfiled), "{misfiled} misfiled rides");
    assert_eq!(owned("accounts", "name = 'Cash'", REVIEWER).await?, 1);
    assert!(owned("transactions", "description = 'Amazon.com Purchase'", REVIEWER).await? > 0);
    assert_eq!(owned("transactions", "source <> 'enablebanking'", REVIEWER).await?, 0);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_press_account_is_reset_daily_once_its_password_is_set(app: Application) -> laravel::Result<()> {
    let output = app
        .command("schedule:list")
        .await
        .assert_successful()
        .output()
        .to_owned();
    // The list shows the UTC minute it wakes at; a filter checks 04:00 in Madrid.
    let entry = output.lines().find(|line| line.starts_with("demo:reset --press"));
    assert!(entry.is_some_and(|line| line.contains("0 * * * *")), "{output}");

    demo_config().await?;
    assert!(app::console::demo::press_account_configured().await?);
    set_config(serde_json::json!({ "app.press.password": null })).await?;
    assert!(!app::console::demo::press_account_configured().await?);
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_reviewer_account_is_reset_daily_once_its_password_is_set(app: Application) -> laravel::Result<()> {
    let output = app
        .command("schedule:list")
        .await
        .assert_successful()
        .output()
        .to_owned();
    // The list shows the UTC minute it wakes at; a filter checks 04:10 in Madrid.
    let entry = output.lines().find(|line| line.starts_with("demo:reset --review"));
    assert!(entry.is_some_and(|line| line.contains("10 * * * *")), "{output}");

    demo_config().await?;
    assert!(app::console::demo::review_account_configured().await?);
    set_config(serde_json::json!({ "app.review.password": null })).await?;
    assert!(!app::console::demo::review_account_configured().await?);
    Ok(())
}
