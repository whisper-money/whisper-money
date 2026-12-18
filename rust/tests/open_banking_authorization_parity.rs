//! The Enable Banking authorization flow against PHP: the steps
//! `fixtures/open-banking-authorization-by-php.php` took for random users (the bank picker,
//! starting, renewing and reconnecting an authorization, the bank's callback), taken again here from
//! the same rows with the provider giving the same replies, comparing each response, what was sent
//! to the provider, the rows left and the sync jobs queued. No provider is reached.

use std::collections::HashMap;

use app::jobs::banking::SyncBankingConnectionJob;
use app::models::User;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db;
use laravel::http::client as http;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

const FIXTURE: &str = include_str!("fixtures/open-banking-authorization-by-php.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture")
}

fn without_subscriptions() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .create()
}

fn with_subscriptions() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// A canned reply of the fixture as the fake gives it.
fn reply(answer: &Value) -> http::FakeHandler {
    match answer["kind"].as_str() {
        Some("timeout") => http::failed_connection(),
        Some("raw") => http::response()
            .status(status_of(answer))
            .body(answer["body"].as_str().unwrap_or_default().to_owned())
            .into(),
        _ => http::response()
            .status(status_of(answer))
            .json(answer["json"].clone())
            .into(),
    }
}

fn status_of(answer: &Value) -> u16 {
    u16::try_from(answer["status"].as_u64().unwrap_or(200)).expect("a status")
}

/// A JWT's part, decoded, or null.
fn jwt_part(token: &str, index: usize) -> Value {
    token
        .split('.')
        .nth(index)
        .and_then(|part| URL_SAFE_NO_PAD.decode(part).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

/// What a step sent to the provider, as the fixture records it.
fn sent(request: &http::Request, known: &[String]) -> Value {
    let token = request
        .header("authorization")
        .unwrap_or_default()
        .trim_start_matches("Bearer ");
    let mut claims = jwt_part(token, 1);
    let lifetime = match (claims["exp"].as_i64(), claims["iat"].as_i64()) {
        (Some(exp), Some(iat)) => json!(exp - iat),
        _ => json!(0),
    };
    if let Some(claims) = claims.as_object_mut() {
        claims.remove("iat");
        claims.remove("exp");
    }
    let mut body = if request.method() == "GET" {
        Value::Null
    } else {
        serde_json::from_slice(request.body()).unwrap_or(Value::Null)
    };
    if let Some(state) = body["state"].as_str()
        && !known.iter().any(|token| token == state)
    {
        body["state"] = json!(format!("random:{}", state.len()));
    }

    json!({
        "method": request.method().as_str(),
        "url": request.url(),
        "body": body,
        "accept": request.header("accept"),
        "jwt": { "header": jwt_part(token, 0), "claims": claims, "lifetime": lifetime },
    })
}

/// What the browser would see of a response, as the fixture's `$call` records it.
fn seen(response: &laravel::testing::TestResponse) -> Value {
    let status = response.status().as_u16();
    let mut seen = json!({ "status": status });
    let text = response.text();
    if let Some(location) = response.header("location") {
        seen["location"] = json!(location);
        seen["flash"] = json!({
            "success": response.session("success").cloned().unwrap_or(Value::Null),
            "error": response.session("error").cloned().unwrap_or(Value::Null),
        });
    } else if let Some(page) = page_of(&text) {
        let props = &page["props"];
        let mut picked = serde_json::Map::new();
        for key in ["status", "message", "bank"] {
            if let Some(value) = props.get(key) {
                picked.insert(key.to_owned(), value.clone());
            }
        }
        seen["page"] = json!({ "component": page["component"], "props": picked });
    } else if status < 500 {
        seen["json"] = serde_json::from_str(&text).unwrap_or(Value::Null);
    }

    seen
}

fn page_of(html: &str) -> Option<Value> {
    let start = html.find(r#"type="application/json">"#)? + r#"type="application/json">"#.len();
    let end = start + html[start..].find("</script>")?;

    serde_json::from_str(&html[start..end]).ok()
}

/// Names rows a step made in the order they appear, as the fixture's `$label` does.
#[derive(Default)]
struct Labels(HashMap<String, String>);

impl Labels {
    fn connection(&mut self, id: &str, known: &[String]) -> String {
        if known.iter().any(|known| known == id) {
            return id.to_owned();
        }
        let next = self.0.len();
        self.0
            .entry(id.to_owned())
            .or_insert_with(|| format!("new-connection-{next}"))
            .clone()
    }
}

async fn rows(sql: String) -> laravel::Result<Vec<Value>> {
    let text: Option<String> = db::default_connection()?.query(db::AssertSqlSafe(sql)).scalar().await?;

    Ok(text
        .map(|text| serde_json::from_str(&text))
        .transpose()?
        .unwrap_or_else(|| json!([]))
        .as_array()
        .cloned()
        .unwrap_or_default())
}

/// The rows of the users the flow reads and writes, as the fixture's `$effects` records them.
async fn effects(user_ids: &[String], known: &[String], labels: &mut Labels) -> laravel::Result<Value> {
    let users = user_ids
        .iter()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let connections = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'user_id', user_id, 'provider', provider, \
         'authorization_id', authorization_id, 'state_token', state_token, 'session_id', session_id, \
         'aspsp', JSON_ARRAY(aspsp_name, aspsp_country, aspsp_logo), 'status', status, \
         'valid_until', DATE_FORMAT(valid_until, '%Y-%m-%d %H:%i:%s'), 'error_message', error_message, \
         'consecutive_sync_failures', consecutive_sync_failures, 'pending_accounts_data', pending_accounts_data, \
         'deleted', deleted_at IS NOT NULL)) AS CHAR) FROM banking_connections WHERE user_id IN ({users})"
    ))
    .await?;
    let mut connections: Vec<Value> = connections
        .into_iter()
        .map(|mut row| {
            let id = labels.connection(row["id"].as_str().unwrap_or_default(), known);
            row["id"] = json!(id);
            if let Some(token) = row["state_token"].as_str()
                && !known.iter().any(|known| known == token)
            {
                row["state_token"] = json!(format!("random:{}", token.len()));
            }
            row["deleted"] = json!(row["deleted"].as_i64() == Some(1) || row["deleted"] == json!(true));
            row
        })
        .collect();
    connections.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));

    let accounts = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('id', accounts.id, 'banking_connection_id', banking_connection_id, \
         'external_account_id', external_account_id, 'name', accounts.name, 'type', type, \
         'currency_code', currency_code, 'iban', iban, \
         'bank', IF(bank_id IS NULL, NULL, COALESCE(banks.name, 'missing')))) AS CHAR) \
         FROM accounts LEFT JOIN banks ON banks.id = accounts.bank_id WHERE accounts.user_id IN ({users})"
    ))
    .await?;
    let mut accounts: Vec<Value> = accounts
        .into_iter()
        .map(|mut row| {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            if !known.contains(&id) {
                row["id"] = json!(format!(
                    "new:{}:{}",
                    row["external_account_id"].as_str().unwrap_or_default(),
                    row["name"].as_str().unwrap_or_default()
                ));
            }
            if let Some(connection) = row["banking_connection_id"].as_str().map(ToOwned::to_owned) {
                row["banking_connection_id"] = json!(labels.connection(&connection, known));
            }
            row
        })
        .collect();
    accounts.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));

    let mut banks = rows(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('name', name, 'logo', logo)) AS CHAR) FROM banks WHERE user_id IS NULL"
            .to_owned(),
    )
    .await?;
    banks.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));

    Ok(json!({ "connections": connections, "accounts": accounts, "banks": banks }))
}

#[derive(Default)]
struct Tally {
    users: usize,
    steps: HashMap<String, usize>,
    statuses: HashMap<u64, usize>,
    provider_requests: usize,
    jobs: usize,
    missing_models: usize,
    mismatches: Vec<String>,
}

/// The difference every route that binds a model has, not this port's: Laravel for Rust answers a
/// missing model with `Not Found` where PHP names it.
fn missing_model_message(rust: &Value, php: &Value) -> bool {
    php["status"] == 404
        && rust["status"] == 404
        && php["json"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("No query results for model"))
        && rust["json"]["message"] == "Not Found"
}

fn compared(label: &str, rust: &Value, php: &Value, mismatches: &mut Vec<String>) {
    if let Some(difference) = first_difference(label, rust, php) {
        mismatches.push(difference);
    }
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture = fixture();
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let queue = queue::fake();
    let mut tally = Tally::default();

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        let mut sql = vec![json!("DELETE FROM banks")];
        sql.extend(scenario["sql"].as_array().expect("inserts").iter().cloned());
        replay(&json!(sql)).await?;
        tally.users += 1;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let user = User::query()
            .filter(User::id.eq(user_id))
            .first()
            .await?
            .expect("the user");
        let other_id = scenario["other"].as_str().expect("the other user").to_owned();
        let known: Vec<String> = serde_json::from_value(scenario["known"].clone())?;
        let mut labels = Labels::default();

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            laravel::cache::flush().await?;
            let op = step["op"].as_str().expect("an op");
            *tally.steps.entry(op.to_owned()).or_default() += 1;
            let label = format!("group {index}, scenario {number}, step {step_number} ({op})");
            let mut replies = http::sequence();
            for answer in step["answers"].as_array().expect("answers") {
                replies = replies.push(reply(answer));
            }
            let fake = http::fake().with("*", replies.when_empty(http::response().status(404).json(json!([]))));
            let pushed_before = queue.pushed::<SyncBankingConnectionJob>().len();

            let uri = step["uri"].as_str().expect("a uri");
            let mut request = if step["method"] == "POST" {
                app.post(uri)
            } else {
                app.get(uri)
            }
            .header("Accept", "application/json");
            if !step["body"].is_null() {
                request = request.json(step["body"].clone());
            }
            if step["signed_in"] == true {
                request = request.acting_as(&user);
            }
            let response = request.await;

            let php = &step["response"];
            *tally
                .statuses
                .entry(php["status"].as_u64().unwrap_or_default())
                .or_default() += 1;
            let requests: Vec<Value> = fake.sent().iter().map(|request| sent(request, &known)).collect();
            tally.provider_requests += requests.len();
            compared(
                &format!("{label} sent"),
                &json!(requests),
                &step["sent"],
                &mut tally.mismatches,
            );
            let effects = effects(&[user_id.to_string(), other_id.clone()], &known, &mut labels).await?;
            let mut rust = seen(&response);
            if let Some(id) = rust["json"]["connection_id"].as_str().map(ToOwned::to_owned) {
                rust["json"]["connection_id"] = json!(labels.connection(&id, &known));
            }
            if let Some(location) = rust["location"].as_str() {
                let location = labels
                    .0
                    .iter()
                    .fold(location.to_owned(), |location, (id, label)| location.replace(id, label));
                rust["location"] = json!(location);
            }
            if missing_model_message(&rust, php) {
                tally.missing_models += 1;
            } else {
                compared(&label, &rust, php, &mut tally.mismatches);
            }
            let jobs: Vec<Value> = queue.pushed::<SyncBankingConnectionJob>()[pushed_before..]
                .iter()
                .map(|job| {
                    json!([
                        labels.connection(&job.banking_connection.id.to_string(), &known),
                        job.trigger,
                        job.full_sync,
                    ])
                })
                .collect();
            tally.jobs += jobs.len();
            compared(
                &format!("{label} jobs"),
                &json!(jobs),
                &step["jobs"],
                &mut tally.mismatches,
            );
            compared(
                &format!("{label} effects"),
                &effects,
                &step["effects"],
                &mut tally.mismatches,
            );
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(tally.users >= 20, "only {} users compared", tally.users);
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches over {} users, steps {:?}:\n{}",
        tally.mismatches.len(),
        tally.users,
        tally.steps,
        tally.mismatches.join("\n")
    );
    eprintln!(
        "{} users, steps {:?}, statuses {:?}, {} provider requests, {} sync jobs: 0 mismatches \
         ({} missing models named only by PHP)",
        tally.users, tally.steps, tally.statuses, tally.provider_requests, tally.jobs, tally.missing_models
    );
}

#[laravel::test(app = without_subscriptions)]
async fn the_authorization_flow_answers_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

/// With subscriptions on: who is sent to the paywall or to billing instead of the bank.
#[laravel::test(app = with_subscriptions)]
async fn the_authorization_flow_behind_the_paywall_answers_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}
