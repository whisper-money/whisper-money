//! The data the dashboard reads for its user widgets, against PHP: the reads
//! `fixtures/widget-data-by-php.php` made for random owners (on the paid plan or not, or the shared
//! demo account) of one widget's data, a dashboard's, and lazy calls with params, sent again here
//! from the same rows. Each answer (status, JSON body, every call's status and body inside it) and
//! the `api_requests` rows the calls left are compared.

use std::collections::HashMap;

use app::models::User;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::{first_difference, replay, whole_floats_as_integers};

mod support;

/// The endpoints the API v1 port does not serve yet, which answer `501` (TODO(D7)).
const NOT_YET: [&str; 3] = ["GET /automation-rules", "GET /achievements", "GET /analytics/cashflow"];

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// Every call answer inside a response body, by its path, so one the port can't serve yet can be
/// left out on both sides.
fn calls(body: &mut Value) -> Vec<&mut Value> {
    if body.get("key").is_some() && body.get("status").is_some() {
        return vec![body];
    }
    let Value::Object(entries) = body else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (name, value) in entries.iter_mut() {
        match (name.as_str(), value) {
            ("data", Value::Object(data)) => found.extend(data.values_mut()),
            ("widgets", Value::Object(widgets)) => {
                for widget in widgets.values_mut() {
                    if let Some(Value::Object(data)) = widget.get_mut("data") {
                        found.extend(data.values_mut());
                    }
                }
            }
            _ => {}
        }
    }

    found
}

/// Leaves out of both answers the calls the port answers `501`, counting them.
fn without_not_yet(rust: &mut Value, php: &mut Value) -> usize {
    let mut left_out = 0;
    let rust_calls = calls(rust);
    let php_calls = calls(php);
    if rust_calls.len() != php_calls.len() {
        return 0;
    }
    for (rust, php) in rust_calls.into_iter().zip(php_calls) {
        if rust["status"] == 501 && rust["body"]["code"] == "not_implemented" {
            *rust = Value::Null;
            *php = Value::Null;
            left_out += 1;
        }
    }

    left_out
}

/// The differences every route that binds a model has (issue #1642).
fn known_difference(rust: &Value, php: &Value, plan: Option<&str>) -> Option<&'static str> {
    if php["status"] != 404 {
        return None;
    }
    let named = php["body"]["message"]
        .as_str()
        .is_some_and(|message| message.starts_with("No query results for model"));
    if rust["status"] == 404 && named {
        return Some("missing model message");
    }

    match plan {
        Some("unpaid" | "free") if rust["location"] == "/subscribe" => Some("missing model behind the paywall"),
        _ => None,
    }
}

async fn api_requests(users: &[String]) -> laravel::Result<Value> {
    let users_in = users.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(", ");
    let sql = format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT('user_id', user_id, 'method', method, \
         'endpoint', endpoint, 'credential', credential, 'status', status)), JSON_ARRAY()) AS CHAR) \
         FROM api_requests WHERE user_id IN ({users_in})"
    );
    let text = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_else(|| "[]".to_owned());

    Ok(serde_json::from_str(&text)?)
}

/// The rows of calls to an endpoint the port serves, sorted as PHP sorted them.
fn served_requests(rows: &Value) -> Vec<Value> {
    let not_yet: Vec<String> = NOT_YET
        .iter()
        .map(|endpoint| {
            let path = endpoint.trim_start_matches("GET /");
            if path.starts_with("analytics") {
                format!("api.v1.{}", path.replace('/', "."))
            } else {
                format!("api.v1.{path}.index")
            }
        })
        .collect();
    let mut rows: Vec<Value> = rows
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| !not_yet.iter().any(|endpoint| row["endpoint"] == endpoint.as_str()))
        .cloned()
        .collect();
    rows.sort_by_key(|row| {
        (
            row["endpoint"].to_string(),
            row["status"].as_u64(),
            row["user_id"].to_string(),
        )
    });

    rows
}

#[laravel::test(app = app_with_subscriptions)]
async fn widget_data_answers_as_php_does(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/widget-data-by-php.json"))?;
    let (mut steps, mut mismatches, mut left_out) = (0, Vec::new(), 0);
    let mut known_differences: HashMap<&str, usize> = HashMap::new();
    let mut statuses: HashMap<String, usize> = HashMap::new();
    app.travel_to("2026-06-15T10:05:00Z".parse::<Timestamp>()?);
    let user_ids = regex::Regex::new(r"INSERT INTO `users` \(`id`").expect("a pattern");
    let first_ids = regex::Regex::new(r"\('([0-9a-f-]{36})'").expect("a pattern");
    let origin = regex::Regex::new(r"^https?://[^/]+").expect("a pattern");

    for (index, scenario) in scenarios.iter().enumerate() {
        db::default_connection()?
            .query(db::AssertSqlSafe(
                "DELETE FROM users WHERE email = 'demo@whisper.money'".to_owned(),
            ))
            .unprepared()
            .await?;
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let users: Vec<String> = scenario["sql"]
            .as_array()
            .expect("statements")
            .iter()
            .filter_map(Value::as_str)
            .filter(|statement| user_ids.is_match(statement))
            .flat_map(|statement| first_ids.captures_iter(statement).map(|found| found[1].to_owned()))
            .collect();

        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let user = User::find(user_id).await?.expect("the owner");
            let url = step["url"].as_str().expect("a url");
            let response = app.get(url).acting_as(&user).header("accept", "application/json").await;
            let json_body = response
                .header("content-type")
                .is_some_and(|kind| kind.contains("json"));
            let mut rust = json!({
                "status": response.status().as_u16(),
                "location": response.header("location").map(|location| origin.replace(location, "").into_owned()),
                "body": if json_body { response.json() } else { Value::Null },
            });
            // A savings goal's `percentage` is a float `json_encode` writes as `0` when whole.
            whole_floats_as_integers(&mut rust["body"]);
            let mut php = json!({ "status": step["status"], "location": step["location"], "body": step["body"] });
            *statuses.entry(step["status"].to_string()).or_default() += 1;
            left_out += without_not_yet(&mut rust["body"], &mut php["body"]);

            if let Some(known) = known_difference(&rust, &php, scenario["plan"].as_str()) {
                *known_differences.entry(known).or_default() += 1;
            } else if let Some(difference) = first_difference("answer", &rust, &php) {
                mismatches.push(format!("scenario {index} step {number} {url}: {difference}"));
            }
        }

        let rust = served_requests(&api_requests(&users).await?);
        let php = served_requests(&scenario["api_requests"]);
        if let Some(difference) = first_difference("api_requests", &json!(rust), &json!(php)) {
            mismatches.push(format!("scenario {index} api_requests: {difference}"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {steps} steps differ from PHP:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    println!(
        "{steps} steps over {} scenarios match PHP ({statuses:?}), leaving out {left_out} calls to endpoints the port does not serve yet, but for the differences every bound route has: {known_differences:?}",
        scenarios.len()
    );

    Ok(())
}
