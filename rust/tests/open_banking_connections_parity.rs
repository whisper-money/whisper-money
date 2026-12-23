//! Managing connections against PHP: the steps `fixtures/open-banking-connections-by-php.php` took
//! for random users (the connections page, a sync on demand, disconnecting, the account mapping
//! screen and its choices, the manage page and its refresh, linking and unlinking one account),
//! taken again here from the same rows with the provider giving the same replies, comparing each
//! response, what was sent to the provider, the rows left and the sync jobs queued. No provider is
//! reached.

use crate::support;
use std::collections::HashMap;

use crate::support::provider_replay::{
    compared, fake_replying, missing_model_message, page_of, rows, unmatched_route_message,
};
use crate::support::replay;
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::User;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/open-banking-connections-by-php.json");

/// The page props each screen is about, not the ones every page shares.
const OWN_PROPS: [&str; 8] = [
    "connections",
    "connection",
    "bankAccounts",
    "existingAccounts",
    "unmappableAccountNames",
    "syncedAccounts",
    "availableAccounts",
    "discoveredAccounts",
];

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
        let props: serde_json::Map<String, Value> = page["props"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| OWN_PROPS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut props = props;
        if let Some(connection) = props.get_mut("connection").and_then(Value::as_object_mut) {
            connection.shift_remove("broken_at");
        }
        if let Some(Value::Array(connections)) = props.get_mut("connections") {
            for connection in connections {
                // Recorded before the page had them: `open_banking_connections.rs` covers them until
                // the bank's session check (#1538) is ported and this is recorded again.
                if let Some(connection) = connection.as_object_mut() {
                    connection.retain(|key, _| {
                        !matches!(
                            key.as_str(),
                            "requires_action" | "action_reason" | "required_action" | "broken_at"
                        )
                    });
                }
                if is_the_next_scheduled_run(&connection["next_sync_attempt_at"]) {
                    connection["next_sync_attempt_at"] = json!("the next scheduled run");
                }
            }
        }
        seen["page"] = json!({ "component": page["component"], "props": props });
    } else if status < 500 {
        seen["json"] = serde_json::from_str(&text).unwrap_or(Value::Null);
    }

    seen
}

/// Whether a date is the next six-hour mark of the wall clock, which the scheduler reads rather
/// than the frozen one, so the fixture only checks it is that.
fn is_the_next_scheduled_run(at: &Value) -> bool {
    let Some(at) = at.as_str().and_then(|at| at.parse::<Timestamp>().ok()) else {
        return false;
    };
    let now = Timestamp::now().as_second();

    at.as_second() % 21_600 == 0 && at.as_second() > now && at.as_second() <= now + 21_600
}

/// The labels of the rows the steps made, as the fixture's `$labels` gives them: an account by what
/// it syncs and its name, a bank by its name.
async fn labels(users: &str, known: &[String]) -> laravel::Result<HashMap<String, String>> {
    let accounts = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_ARRAY(id, CONCAT('new:', COALESCE(external_account_id, ''), ':', name))) AS CHAR) \
         FROM accounts WHERE user_id IN ({users})"
    ))
    .await?;
    let banks =
        rows("SELECT CAST(JSON_ARRAYAGG(JSON_ARRAY(id, CONCAT('bank:', name))) AS CHAR) FROM banks".to_owned()).await?;

    Ok(accounts
        .into_iter()
        .chain(banks)
        .filter_map(|row| Some((row[0].as_str()?.to_owned(), row[1].as_str()?.to_owned())))
        .filter(|(id, _)| !known.contains(id))
        .collect())
}

/// `value` with the new rows' ids as their labels, and lists of rows ordered by id, as the
/// fixture's `$normalized` does.
fn normalized(value: &Value, labels: &HashMap<String, String>) -> Value {
    match value {
        Value::String(text) => json!(labels.get(text).unwrap_or(text)),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), normalized(value, labels)))
                .collect(),
        ),
        Value::Array(items) => {
            let mut items: Vec<Value> = items.iter().map(|item| normalized(item, labels)).collect();
            if items.first().is_some_and(|first| first.get("id").is_some()) {
                items.sort_by_cached_key(|item| item["id"].to_string());
            }
            Value::Array(items)
        }
        other => other.clone(),
    }
}

/// The rows of the users the steps read and write, as the fixture's `$effects` records them.
async fn effects(users: &str, labels: &HashMap<String, String>) -> laravel::Result<Value> {
    let mut connections = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'status', status, 'session_id', session_id, \
         'error_message', error_message, 'consecutive_sync_failures', consecutive_sync_failures, \
         'rate_limited_until', DATE_FORMAT(rate_limited_until, '%Y-%m-%d %H:%i:%s'), \
         'pending_accounts_data', pending_accounts_data, 'deleted', deleted_at IS NOT NULL IS TRUE)) AS CHAR) \
         FROM banking_connections WHERE user_id IN ({users})"
    ))
    .await?;
    for connection in &mut connections {
        connection["deleted"] = json!(connection["deleted"] == json!(1) || connection["deleted"] == json!(true));
    }
    connections.sort_by_cached_key(|row| row["id"].as_str().unwrap_or_default().to_owned());

    let mut accounts = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('id', accounts.id, 'banking_connection_id', banking_connection_id, \
         'external_account_id', external_account_id, 'name', accounts.name, 'type', type, \
         'currency_code', currency_code, 'iban', iban, \
         'bank', IF(bank_id IS NULL, NULL, COALESCE(banks.name, 'missing')), \
         'linked_at', DATE_FORMAT(linked_at, '%Y-%m-%d %H:%i:%s'), 'deleted', accounts.deleted_at IS NOT NULL)) AS CHAR) \
         FROM accounts LEFT JOIN banks ON banks.id = accounts.bank_id WHERE accounts.user_id IN ({users})"
    ))
    .await?;
    for account in &mut accounts {
        let id = account["id"].as_str().unwrap_or_default().to_owned();
        if let Some(label) = labels.get(&id) {
            account["id"] = json!(label);
        }
        account["deleted"] = json!(account["deleted"] == json!(1) || account["deleted"] == json!(true));
    }
    accounts.sort_by_cached_key(|row| row["id"].as_str().unwrap_or_default().to_owned());

    let mut movements = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_ARRAY(id, deleted_at IS NOT NULL)) AS CHAR) FROM transactions \
         WHERE user_id IN ({users})"
    ))
    .await?;
    for movement in &mut movements {
        movement[1] = json!(movement[1] == json!(1) || movement[1] == json!(true));
    }
    movements.sort_by_cached_key(|row| row[0].as_str().unwrap_or_default().to_owned());

    let mut balances: Vec<Value> = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(account_balances.id) AS CHAR) FROM account_balances \
         JOIN accounts ON accounts.id = account_balances.account_id WHERE accounts.user_id IN ({users})"
    ))
    .await?;
    balances.sort_by_cached_key(|id| id.as_str().unwrap_or_default().to_owned());

    let mut banks = rows(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('name', name, 'logo', logo)) AS CHAR) FROM banks WHERE user_id IS NULL"
            .to_owned(),
    )
    .await?;
    banks.sort_by_cached_key(|row| row["name"].as_str().unwrap_or_default().to_owned());

    let mut currencies = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_ARRAY(id, currency_code)) AS CHAR) FROM users WHERE id IN ({users})"
    ))
    .await?;
    currencies.sort_by_cached_key(|row| row[0].as_str().unwrap_or_default().to_owned());

    Ok(json!({
        "connections": connections,
        "accounts": accounts,
        "transactions": movements,
        "balances": balances,
        "banks": banks,
        "currency": currencies.iter().map(|row| row[1].clone()).collect::<Vec<_>>(),
    }))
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

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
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
        let users = format!("'{user_id}', '{}'", scenario["other"].as_str().expect("the other user"));
        let known: Vec<String> = serde_json::from_value(scenario["known"].clone())?;
        let mut expected_effects = Value::Null;

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            laravel::cache::flush().await?;
            let op = step["op"].as_str().expect("an op");
            *tally.steps.entry(op.to_owned()).or_default() += 1;
            let label = format!("group {index}, scenario {number}, step {step_number} ({op})");
            let fake = fake_replying(&step["answers"]);
            let pushed_before = queue.pushed::<SyncBankingConnectionJob>().len();

            let uri = step["uri"].as_str().expect("a uri");
            let mut request = match step["method"].as_str() {
                Some("POST") => app.post(uri),
                Some("DELETE") => app.delete(uri),
                _ => app.get(uri),
            }
            .header("Accept", "application/json")
            .header("Referer", "http://localhost/came-from")
            .acting_as(&user);
            if !step["body"].is_null() {
                request = request.json(step["body"].clone());
            }
            let response = request.await;

            let php = &step["response"];
            *tally
                .statuses
                .entry(php["status"].as_u64().unwrap_or_default())
                .or_default() += 1;
            let requests: Vec<Value> = fake
                .sent()
                .iter()
                .map(|request| json!({ "method": request.method().as_str(), "url": request.url() }))
                .collect();
            tally.provider_requests += requests.len();
            compared(
                &format!("{label} sent"),
                &json!(requests),
                &step["sent"],
                &mut tally.mismatches,
            );

            let labels = labels(&users, &known).await?;
            let rust = normalized(&seen(&response), &labels);
            if missing_model_message(&rust, php) || unmatched_route_message(&rust, php) {
                tally.missing_models += 1;
            } else {
                compared(&label, &rust, php, &mut tally.mismatches);
            }
            let jobs: Vec<Value> = queue.pushed::<SyncBankingConnectionJob>()[pushed_before..]
                .iter()
                .map(|job| json!([job.banking_connection.id, job.trigger, job.full_sync]))
                .collect();
            tally.jobs += jobs.len();
            compared(
                &format!("{label} jobs"),
                &json!(jobs),
                &step["jobs"],
                &mut tally.mismatches,
            );
            // The fixture leaves out effects a step didn't change.
            if !step["effects"].is_null() {
                expected_effects = step["effects"].clone();
            }
            compared(
                &format!("{label} effects"),
                &effects(&users, &labels).await?,
                &expected_effects,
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
async fn managing_connections_answers_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

/// With subscriptions on: who is sent to the paywall or to billing instead of syncing.
#[laravel::test(app = with_subscriptions)]
async fn managing_connections_behind_the_paywall_answers_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

/// Steps that reach the provider: refreshing the manage page and disconnecting.
#[laravel::test(app = without_subscriptions)]
async fn what_reaches_the_provider_answers_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 2).await?);

    Ok(())
}
