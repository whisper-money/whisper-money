//! New credentials for a connection against PHP: the form submissions
//! `fixtures/connection-credentials.json` made for random users, made again here from the
//! same rows with the provider giving the same replies, comparing each response (where it
//! redirects, the message and errors it flashes), what was sent to the provider, the connections
//! afterwards (credentials decrypted) and the sync jobs queued. No provider is reached.

use crate::support::provider_replay::{
    compared, fake_replying, jwt_of, missing_model_message, rows, signed, unsigned_url, without_nonce,
};
use crate::support::replay;
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::User;
use app::support::sleep;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/connection-credentials.json");

fn app_with(subscriptions: bool) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", if subscriptions { "true" } else { "false" })
        .with_env("APP_URL", "http://localhost")
        .create()
}

fn without_subscriptions() -> Application {
    app_with(false)
}

fn with_subscriptions() -> Application {
    app_with(true)
}

fn seen(response: &laravel::testing::TestResponse) -> Value {
    let mut seen = json!({ "status": response.status().as_u16() });
    if let Some(location) = response.header("location") {
        seen["location"] = json!(location);
        seen["flash"] = response.session("success").cloned().unwrap_or(Value::Null);
        seen["errors"] = response
            .session("errors")
            .and_then(|errors| errors.get("default"))
            .filter(|errors| errors.as_object().is_some_and(|errors| !errors.is_empty()))
            .cloned()
            .unwrap_or_else(|| json!([]));
    }

    seen
}

/// The connections, as the fixture's `$effects` reads them, credentials decrypted.
async fn effects(ids: &[String]) -> laravel::Result<Value> {
    let ids = ids.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(", ");
    let mut connections = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'api_token', api_token, 'api_secret', api_secret, \
         'status', status, 'error_message', error_message, 'consecutive_sync_failures', consecutive_sync_failures, \
         'broken_at', DATE_FORMAT(broken_at, '%Y-%m-%d %H:%i:%s'), 'action_required_reason', action_required_reason, \
         \
         'ledger_synced_until', DATE_FORMAT(ledger_synced_until, '%Y-%m-%d %H:%i:%s'))) AS CHAR) \
         FROM banking_connections WHERE id IN ({ids})"
    ))
    .await?;
    for connection in &mut connections {
        for column in ["api_token", "api_secret"] {
            if let Some(payload) = connection[column].as_str() {
                connection[column] = json!(laravel::crypt::decrypt_string(payload)?);
            }
        }
    }
    connections.sort_by_cached_key(|row| row["id"].as_str().unwrap_or_default().to_owned());

    Ok(json!(connections))
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let queue = queue::fake();
    // Bitpanda's 429s are retried after a backoff; PHP's fixture skips it too.
    let _pauses = sleep::fake();
    let mut mismatches = Vec::new();
    let (mut steps, mut requests, mut jobs, mut missing) = (0, 0, 0, 0);
    let mut statuses = std::collections::BTreeMap::<u64, usize>::new();

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        replay(&scenario["sql"]).await?;
        // The fixture's ciphertext is under the APP_KEY it was made with, not this run's.
        let mut ids = Vec::new();
        for (id, credentials) in scenario["credentials"].as_object().expect("credentials") {
            ids.push(id.clone());
            for column in ["api_token", "api_secret"] {
                let value = match credentials[column].as_str() {
                    Some(plaintext) => format!("'{}'", laravel::crypt::encrypt_string(plaintext)?.replace('\'', "''")),
                    None => "NULL".to_owned(),
                };
                replay(&json!([format!(
                    "UPDATE banking_connections SET {column} = {value} WHERE id = '{id}'"
                )]))
                .await?;
            }
        }
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let user = User::query()
            .filter(User::id.eq(user_id))
            .first()
            .await?
            .expect("the user");

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            laravel::cache::flush().await?;
            let label = format!("group {index}, scenario {number}, step {step_number}");
            let fake = fake_replying(&step["answers"]);
            // Kraken signs with the secret as the request trims it.
            let secret = step["body"]["api_secret"].as_str().map_or("", str::trim);
            let pushed_before = queue.pushed::<SyncBankingConnectionJob>().len();
            let uri = format!(
                "/settings/connections/{}/credentials",
                step["connection"].as_str().expect("a connection")
            );
            let response = app
                .patch(&uri)
                .json(step["body"].clone())
                // A form submitted from the page, as PHP's was: `json()` asks for JSON back.
                .header("Accept", "text/html")
                .header("Referer", "http://localhost/settings/connections")
                .acting_as(&user)
                .await;

            let recorded = &step["response"];
            *statuses
                .entry(recorded["status"].as_u64().unwrap_or_default())
                .or_default() += 1;
            let rust = seen(&response);
            if missing_model_message(&rust, recorded) {
                missing += 1;
            } else {
                compared(&label, &rust, recorded, &mut mismatches);
            }

            let sent: Vec<Value> = fake
                .sent()
                .iter()
                .map(|request| {
                    let coinbase = request.url().contains("api.coinbase.com");
                    json!({
                        "method": request.method().as_str(),
                        "url": unsigned_url(request.url()),
                        "authorization": if coinbase { None } else { request.header("authorization") },
                        "jwt": if coinbase { jwt_of(request, &step["public_key"]) } else { Value::Null },
                        "x-auth-token": request.header("x-auth-token"),
                        "x-api-key": request.header("x-api-key"),
                        "api-key": request.header("api-key"),
                        "x-mbx-apikey": request.header("x-mbx-apikey"),
                        "body": without_nonce(request.body()),
                        "signed": signed(request, secret),
                    })
                })
                .collect();
            requests += sent.len();
            compared(&format!("{label} sent"), &json!(sent), &step["sent"], &mut mismatches);

            let queued: Vec<Value> = queue.pushed::<SyncBankingConnectionJob>()[pushed_before..]
                .iter()
                .map(|job| json!([job.banking_connection.id, job.trigger, job.full_sync]))
                .collect();
            jobs += queued.len();
            compared(&format!("{label} jobs"), &json!(queued), &step["jobs"], &mut mismatches);
            compared(
                &format!("{label} effects"),
                &effects(&ids).await?,
                &step["effects"],
                &mut mismatches,
            );
        }
    }

    eprintln!(
        "group {index}: {} users, {steps} submissions, statuses {statuses:?}, {requests} requests to the provider, \
         {jobs} syncs queued, {missing} missing models, {} mismatches",
        group["scenarios"].as_array().map_or(0, Vec::len),
        mismatches.len()
    );
    assert!(
        mismatches.is_empty(),
        "{}",
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}

#[laravel::test(app = without_subscriptions)]
async fn updating_credentials_matches_the_recording(app: Application) -> laravel::Result<()> {
    replay_group(&app, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn updating_credentials_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    replay_group(&app, 1).await
}
