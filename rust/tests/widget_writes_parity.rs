//! What the dashboard sends back about the user widgets it draws, against PHP: the runtime error
//! reports and state writes `fixtures/widget-writes.json` sent for random owners (on the paid
//! plan or not, or the shared demo account) about their widgets and a stranger's, sent again here
//! from the same rows. Each answer (status, JSON body) and the widgets' rows at the end are
//! compared.

use std::collections::HashMap;

use crate::support::{first_difference, replay};
use app::models::User;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

async fn send(app: &Application, user: &User, step: &Value) -> Value {
    let uri = step["uri"].as_str().expect("a uri");
    let request = match step["method"].as_str().expect("a method") {
        "POST" => app.post(uri),
        "PATCH" => app.patch(uri),
        other => panic!("{other}"),
    }
    .acting_as(user)
    .header("content-type", "application/json")
    .header("accept", "application/json");
    let response = request.body(step["payload"].to_string()).await;
    let json_body = response
        .header("content-type")
        .is_some_and(|kind| kind.contains("json"));

    json!({
        "status": response.status().as_u16(),
        "body": if json_body { response.json() } else { Value::Null },
    })
}

/// The scenario's widgets, their JSON columns decoded.
async fn widgets(users: &[Uuid]) -> laravel::Result<Value> {
    let users_in = users.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(", ");
    let sql = format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'state', state, 'last_error', last_error, \
         'last_error_at', DATE_FORMAT(last_error_at, '%Y-%m-%d %H:%i:%s'), 'revision', revision, \
         'updated_at', DATE_FORMAT(updated_at, '%Y-%m-%d %H:%i:%s'))), JSON_ARRAY()) AS CHAR) \
         FROM widget_definitions WHERE user_id IN ({users_in})"
    );
    let text = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_else(|| "[]".to_owned());
    let mut rows: Vec<Value> = serde_json::from_str(&text)?;
    rows.sort_by_key(|row| row["id"].to_string());

    Ok(json!({ "widget_definitions": rows }))
}

/// The differences every route that binds a model has, not this port's: Laravel for Rust answers a
/// missing model with `Not Found` where PHP names it, and binds it in the handler, after the
/// paywall and the shared-account block, where PHP's `SubstituteBindings` runs before both.
fn known_difference(rust: &Value, recorded: &Value, plan: Option<&str>) -> Option<&'static str> {
    if recorded["status"] != 404 {
        return None;
    }
    let named = recorded["body"]["message"]
        .as_str()
        .is_some_and(|message| message.starts_with("No query results for model"));
    if rust["status"] == 404 && named && rust["body"]["message"] == "Not Found" {
        return Some("missing model message");
    }

    match plan {
        Some("unpaid") if rust["status"] == 302 => Some("missing model behind the paywall"),
        Some("demo") if rust["status"] == 403 => Some("missing model behind the shared-account block"),
        _ => None,
    }
}

#[laravel::test(app = app_with_subscriptions)]
async fn widget_error_reports_and_state_writes_answer_as_recorded(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/widget-writes.json"))?;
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
        let users: Vec<Uuid> = first_ids
            .captures_iter(scenario["sql"][0].as_str().expect("the users' insert"))
            .map(|found| found[1].parse().expect("a uuid"))
            .collect();

        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let user = User::find(user_id).await?.expect("the owner");
            let answer = send(&app, &user, step).await;
            let expected = json!({ "status": step["status"], "body": step["body"] });
            *statuses
                .entry(format!("{} {}", step["method"], step["status"]))
                .or_default() += 1;
            if let Some(known) = known_difference(&answer, &expected, scenario["plan"].as_str()) {
                *known_differences.entry(known).or_default() += 1;
            } else if let Some(difference) = first_difference("answer", &answer, &expected) {
                mismatches.push(format!(
                    "scenario {index} step {number} {} {}: {difference}",
                    step["method"], step["uri"]
                ));
            }
        }

        let rust = widgets(&users).await?;
        let mut recorded = scenario["tables"].clone();
        recorded["widget_definitions"]
            .as_array_mut()
            .expect("rows")
            .sort_by_key(|row| row["id"].to_string());
        if let Some(difference) = first_difference("tables", &rust, &recorded) {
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
        "{steps} steps over {} scenarios match PHP ({statuses:?}), but for the differences every bound route has: {known_differences:?}",
        scenarios.len()
    );

    Ok(())
}
