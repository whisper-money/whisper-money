//! Going back to an earlier revision of a user widget, against PHP: the reverts
//! `fixtures/widget-revisions-by-php.php` sent for random owners (on the paid plan or not, or the
//! shared demo account) about their widgets and a stranger's, sent again here from the same rows,
//! with Bun answering as it answered PHP. Each answer (status, redirect, JSON body, flashed errors)
//! and the widgets, revisions and placements at the end are compared.

use std::collections::HashMap;

use app::models::User;
use laravel::db;
use laravel::process::{self, Invocation, ProcessFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/widget-revisions-by-php.json")).expect("the fixture")
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// Bun, printing for each source what it printed for PHP.
fn bun(compiled: &[Value]) -> ProcessFake {
    let outputs: HashMap<String, (String, i32)> = compiled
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

    process::fake().with("*", move |invocation: &Invocation| {
        let input: Value = serde_json::from_slice(invocation.input().expect("the source")).expect("JSON");
        let (output, exit_code) = outputs
            .get(input["source"].as_str().expect("a source"))
            .expect("a source PHP compiled");

        process::result().output(output.clone()).exit_code(*exit_code)
    })
}

async fn send(app: &Application, user: &User, step: &Value) -> Value {
    let origin = regex::Regex::new(r"^https?://[^/]+").expect("a pattern");
    let uri = step["uri"].as_str().expect("a uri");
    let mut request = app
        .post(uri)
        .acting_as(user)
        .header("content-type", "application/json")
        .header("referer", "http://localhost/dashboard");
    request = if step["as"] == "json" {
        request.header("accept", "application/json")
    } else {
        request
            .header("accept", "text/html, application/xhtml+xml")
            .header("x-inertia", "true")
            .header("x-requested-with", "XMLHttpRequest")
    };
    let response = request.body(step["payload"].to_string()).await;
    let json_body = response
        .header("content-type")
        .is_some_and(|kind| kind.contains("json"));
    let errors = response
        .session("errors.default")
        .filter(|errors| errors.as_object().is_some_and(|errors| !errors.is_empty()))
        .cloned();

    json!({
        "status": response.status().as_u16(),
        "location": response.header("location").map(|location| origin.replace(location, "").into_owned()),
        "body": if json_body { response.json() } else { Value::Null },
        "errors": errors,
    })
}

async fn rows(sql: String) -> laravel::Result<Vec<Value>> {
    let text = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_else(|| "[]".to_owned());

    Ok(serde_json::from_str(&text)?)
}

/// The scenario's widgets, revisions and placements, as the fixture keeps them.
async fn tables(users: &[Uuid], dashboard: &str) -> laravel::Result<Value> {
    let users_in = users.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(", ");
    let mut widgets = rows(format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'name', name, 'manifest', manifest, \
         'source', MD5(source), 'compiled_js', MD5(compiled_js), 'state', state, 'revision', revision, 'last_error', last_error, \
         'last_error_at', DATE_FORMAT(last_error_at, '%Y-%m-%d %H:%i:%s'), \
         'updated_at', DATE_FORMAT(updated_at, '%Y-%m-%d %H:%i:%s'))), JSON_ARRAY()) AS CHAR) \
         FROM widget_definitions WHERE user_id IN ({users_in})"
    ))
    .await?;
    widgets.sort_by_key(|row| row["id"].to_string());
    let mut revisions = rows(format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT('widget_definition_id', widget_definition_id, \
         'number', number, 'manifest', manifest, 'source', MD5(source), 'compiled_js', MD5(compiled_js), \
         'created_via', created_via, 'restored_from', restored_from, \
         'created_at', DATE_FORMAT(created_at, '%Y-%m-%d %H:%i:%s'))), JSON_ARRAY()) AS CHAR) \
         FROM widget_revisions WHERE widget_definition_id IN \
         (SELECT id FROM widget_definitions WHERE user_id IN ({users_in}))"
    ))
    .await?;
    revisions.sort_by_key(|row| (row["widget_definition_id"].to_string(), row["number"].as_u64()));
    let mut placements = rows(format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'width', width, 'height', height, \
         'updated_at', DATE_FORMAT(updated_at, '%Y-%m-%d %H:%i:%s'))), JSON_ARRAY()) AS CHAR) \
         FROM dashboard_widgets WHERE dashboard_id = '{dashboard}'"
    ))
    .await?;
    placements.sort_by_key(|row| row["id"].to_string());

    Ok(json!({ "widget_definitions": widgets, "widget_revisions": revisions, "dashboard_widgets": placements }))
}

/// PHP's rows, sorted as the Rust ones are.
fn php_tables(tables: &Value) -> Value {
    let mut tables = tables.clone();
    let sort = |rows: &mut Value, key: &dyn Fn(&Value) -> String| {
        rows.as_array_mut().expect("rows").sort_by_key(|row| key(row));
    };
    sort(&mut tables["widget_definitions"], &|row| row["id"].to_string());
    sort(&mut tables["widget_revisions"], &|row| {
        format!(
            "{}{:010}",
            row["widget_definition_id"],
            row["number"].as_u64().unwrap_or_default()
        )
    });
    sort(&mut tables["dashboard_widgets"], &|row| row["id"].to_string());

    tables
}

/// The differences every route that binds a model has (issue #1642), and PHP's crash on a stored
/// manifest with a blank string where an array belongs, which Rust refuses as invalid instead.
fn known_difference(rust: &Value, php: &Value, plan: Option<&str>) -> Option<&'static str> {
    if php["status"] == 500 {
        return Some("PHP crashes on a blank string where an array belongs");
    }
    if php["status"] != 404 {
        return None;
    }
    let named = php["body"]["message"]
        .as_str()
        .is_some_and(|message| message.starts_with("No query results for model"));
    if rust["status"] == 404 && (named || php["body"].is_null()) {
        return Some("missing model message");
    }

    match plan {
        Some("unpaid" | "free") if rust["location"] == "/subscribe" => Some("missing model behind the paywall"),
        Some("demo") if rust["status"] == 403 || rust["status"] == 302 => {
            Some("missing model behind the shared-account block")
        }
        _ => None,
    }
}

#[laravel::test(app = app_with_subscriptions)]
async fn reverting_a_widget_answers_as_php_does(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let scenarios = fixture["scenarios"].as_array().expect("scenarios");
    let _bun = bun(fixture["compiled"].as_array().expect("the compiled sources"));
    let (mut steps, mut mismatches) = (0, Vec::new());
    let mut known_differences: HashMap<&str, usize> = HashMap::new();
    let mut statuses: HashMap<String, usize> = HashMap::new();
    app.travel_to("2026-06-15T10:05:00Z".parse::<Timestamp>()?);
    let first_ids = regex::Regex::new(r"\('([0-9a-f-]{36})'").expect("a pattern");

    for (index, scenario) in scenarios.iter().enumerate() {
        // The demo account of an earlier scenario holds the one address it may have.
        db::default_connection()?
            .query(db::AssertSqlSafe(
                "DELETE FROM users WHERE email = 'demo@whisper.money'".to_owned(),
            ))
            .unprepared()
            .await?;
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let statements = scenario["sql"].as_array().expect("statements");
        let users: Vec<Uuid> = first_ids
            .captures_iter(statements[0].as_str().expect("the users' insert"))
            .map(|found| found[1].parse().expect("a uuid"))
            .collect();
        let dashboard = statements
            .iter()
            .filter_map(Value::as_str)
            .find(|statement| statement.starts_with("INSERT INTO `dashboards`"))
            .and_then(|statement| first_ids.captures(statement))
            .map(|found| found[1].to_owned())
            .expect("the dashboard");

        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let user = User::find(user_id).await?.expect("the owner");
            let answer = send(&app, &user, step).await;
            let expected = json!({
                "status": step["status"],
                "location": step["location"],
                "body": step["body"],
                "errors": step["errors"],
            });
            *statuses
                .entry(format!("{} {}", step["as"], step["status"]))
                .or_default() += 1;
            if let Some(known) = known_difference(&answer, &expected, scenario["plan"].as_str()) {
                *known_differences.entry(known).or_default() += 1;
            } else if let Some(difference) = first_difference("answer", &answer, &expected) {
                mismatches.push(format!(
                    "scenario {index} step {number} {} {}: {difference}",
                    step["uri"], step["payload"]
                ));
            }
        }

        let rust = tables(&users, &dashboard).await?;
        if let Some(difference) = first_difference("tables", &rust, &php_tables(&scenario["tables"])) {
            mismatches.push(format!("scenario {index} tables: {difference}"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {steps} steps differ from PHP:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    println!(
        "{steps} steps over {} scenarios match PHP ({statuses:?}), but for the known differences: {known_differences:?}",
        scenarios.len()
    );

    Ok(())
}
