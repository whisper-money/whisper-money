//! Connecting an API-key provider against PHP: the posts to `/open-banking/{provider}/connect`
//! the `fixtures/{wise,indexa,bitpanda,kraken,binance,coinbase,ibkr}-connect.json` files made for
//! random users, made again here from the same rows with the provider giving the same replies, comparing
//! each response, what was sent to the provider (with its credential header or JWT), the user's
//! connections (credentials decrypted) and accounts, the public banks and the sync jobs queued. No
//! provider is reached.

use std::collections::HashMap;

use crate::support::provider_replay::{compared, fake_replying, jwt_of, rows, signed, unsigned_url, without_nonce};
use crate::support::replay;
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{BankingConnection, User};
use app::support::sleep;
use laravel::queue::{self, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const WISE: &str = include_str!("fixtures/wise-connect.json");
const INDEXA_CAPITAL: &str = include_str!("fixtures/indexa-connect.json");
const BITPANDA: &str = include_str!("fixtures/bitpanda-connect.json");
const KRAKEN: &str = include_str!("fixtures/kraken-connect.json");
const BINANCE: &str = include_str!("fixtures/binance-connect.json");
const COINBASE: &str = include_str!("fixtures/coinbase-connect.json");
const INTERACTIVE_BROKERS: &str = include_str!("fixtures/ibkr-connect.json");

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

/// Names the connections a step made in the order they appear, as the fixture's labels do.
#[derive(Default)]
struct Labels(HashMap<String, String>);

impl Labels {
    fn of(&mut self, id: &str) -> String {
        let next = self.0.len();
        self.0
            .entry(id.to_owned())
            .or_insert_with(|| format!("new-connection-{next}"))
            .clone()
    }

    fn replaced(&self, text: &str) -> String {
        self.0
            .iter()
            .fold(text.to_owned(), |text, (id, label)| text.replace(id, label))
    }
}

/// The user's connections and accounts and the public banks, as the fixture's `$effects` reads them.
async fn effects(user: Uuid, labels: &mut Labels) -> laravel::Result<Value> {
    let connections = BankingConnection::query()
        .filter(BankingConnection::user_id.eq(user))
        .order_by(BankingConnection::created_at)
        .order_by(BankingConnection::id)
        .get()
        .await?;
    let mut connections: Vec<Value> = connections
        .into_iter()
        .map(|connection| {
            json!({
                "id": labels.of(&connection.id.to_string()),
                "provider": connection.provider,
                "api_token": connection.api_token.as_ref().map(|token| token.as_str().to_owned()),
                "api_secret": connection.api_secret.as_ref().map(|secret| secret.as_str().to_owned()),
                "aspsp": [connection.aspsp_name, connection.aspsp_country, connection.aspsp_logo],
                "status": connection.status,
                "pending_accounts_data": connection.pending_accounts_data,
            })
        })
        .collect();
    connections.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));

    let accounts = rows(format!(
        "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('banking_connection_id', banking_connection_id, \
         'external_account_id', external_account_id, 'name', accounts.name, 'type', type, \
         'currency_code', currency_code, 'bank', IF(bank_id IS NULL, NULL, COALESCE(banks.name, 'missing')))) AS CHAR), '[]') \
         FROM accounts LEFT JOIN banks ON banks.id = accounts.bank_id WHERE accounts.user_id = '{user}'"
    ))
    .await?;
    let mut accounts: Vec<Value> = accounts
        .into_iter()
        .map(|mut account| {
            if let Some(connection) = account["banking_connection_id"].as_str().map(ToOwned::to_owned) {
                account["banking_connection_id"] = json!(labels.of(&connection));
            }
            // In the fixture's key order, which its sort encodes.
            json!({
                "banking_connection_id": account["banking_connection_id"],
                "external_account_id": account["external_account_id"],
                "name": account["name"],
                "type": account["type"],
                "currency_code": account["currency_code"],
                "bank": account["bank"],
            })
        })
        .collect();
    accounts.sort_by_cached_key(|account| serde_json::to_string(account).unwrap_or_default());

    let mut banks = rows(
        "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('name', name, 'logo', logo)) AS CHAR), '[]') FROM banks WHERE user_id IS NULL"
            .to_owned(),
    )
    .await?;
    banks.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));

    Ok(json!({ "connections": connections, "accounts": accounts, "banks": banks }))
}

fn jobs_since(queue: &QueueFake, before: usize, labels: &mut Labels) -> Value {
    queue.pushed::<SyncBankingConnectionJob>()[before..]
        .iter()
        .map(|job| {
            json!([
                labels.of(&job.banking_connection.id.to_string()),
                job.trigger,
                job.full_sync
            ])
        })
        .collect()
}

async fn replay_group(app: &Application, fixture: &str, index: usize) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(fixture)?;
    let route = fixture["route"]
        .as_str()
        .unwrap_or("/open-banking/wise/connect")
        .to_owned();
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let queue = queue::fake();
    let (mut steps, mut statuses, mut requests, mut jobs) = (0, HashMap::<u64, usize>::new(), 0, 0);
    let mut mismatches = Vec::new();

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        let mut sql = vec![json!("DELETE FROM banks")];
        sql.extend(scenario["sql"].as_array().expect("inserts").iter().cloned());
        replay(&json!(sql)).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let user = User::query()
            .filter(User::id.eq(user_id))
            .first()
            .await?
            .expect("the user");
        let mut labels = Labels::default();

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            laravel::cache::flush().await?;
            steps += 1;
            let label = format!("group {index}, scenario {number}, step {step_number}");
            let fake = fake_replying(&step["answers"]);
            // Kraken and Binance sign with the secret as the request trims it.
            let secret = step["body"]["api_secret"].as_str().map_or("", str::trim);
            let pushed_before = queue.pushed::<SyncBankingConnectionJob>().len();

            let response = app
                .post(&route)
                .header("Accept", "application/json")
                .json(step["body"].clone())
                .acting_as(&user)
                .await;
            let status = response.status().as_u16();
            *statuses.entry(u64::from(status)).or_default() += 1;
            let mut seen = json!({ "status": status });
            if status < 500 {
                let mut body: Value = serde_json::from_str(&response.text()).unwrap_or(Value::Null);
                if let Some(id) = body["connection_id"].as_str().map(ToOwned::to_owned) {
                    body["connection_id"] = json!(labels.of(&id));
                }
                if let Some(url) = body["redirect_url"].as_str().map(ToOwned::to_owned) {
                    body["redirect_url"] = json!(labels.replaced(&url));
                }
                seen["json"] = body;
            }
            compared(&label, &seen, &step["response"], &mut mismatches);

            // Each provider's credential travels in its own header, the ones the fixture recorded;
            // Interactive Brokers' travels in the URL.
            let headers: Vec<String> = step["sent"][0]
                .as_object()
                .into_iter()
                .flat_map(|sent| sent.keys())
                .filter(|key| !matches!(key.as_str(), "method" | "url"))
                .cloned()
                .collect();
            let sent: Vec<Value> = fake
                .sent()
                .iter()
                .map(|request| {
                    let mut sent = json!({ "method": request.method().as_str(), "url": unsigned_url(request.url()) });
                    for header in &headers {
                        sent[header] = match header.as_str() {
                            "body" => json!(without_nonce(request.body())),
                            "signed" => signed(request, secret),
                            "jwt" => jwt_of(request, &step["public_key"]),
                            header => json!(request.header(header)),
                        };
                    }
                    sent
                })
                .collect();
            requests += sent.len();
            compared(&format!("{label} sent"), &json!(sent), &step["sent"], &mut mismatches);

            let effects = effects(user_id, &mut labels).await?;
            compared(&format!("{label} effects"), &effects, &step["effects"], &mut mismatches);
            let queued = jobs_since(&queue, pushed_before, &mut labels);
            jobs += queued.as_array().map_or(0, Vec::len);
            compared(&format!("{label} jobs"), &queued, &step["jobs"], &mut mismatches);
        }
    }

    eprintln!(
        "group {index}: {} users, {steps} posts, statuses {statuses:?}, {requests} requests to the provider, {jobs} syncs queued, {} mismatches",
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
async fn connecting_wise_matches_the_recording(app: Application) -> laravel::Result<()> {
    replay_group(&app, WISE, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_wise_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    replay_group(&app, WISE, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn connecting_indexa_capital_matches_the_recording(app: Application) -> laravel::Result<()> {
    replay_group(&app, INDEXA_CAPITAL, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_indexa_capital_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    replay_group(&app, INDEXA_CAPITAL, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn connecting_bitpanda_matches_the_recording(app: Application) -> laravel::Result<()> {
    // Bitpanda's 429s are retried after a backoff; PHP's fixture skips it too.
    let _pauses = sleep::fake();
    replay_group(&app, BITPANDA, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_bitpanda_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    replay_group(&app, BITPANDA, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn connecting_kraken_matches_the_recording(app: Application) -> laravel::Result<()> {
    // Kraken's 429s, sent or listed in a 200, are retried after a backoff; PHP's fixture skips it.
    let _pauses = sleep::fake();
    replay_group(&app, KRAKEN, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_kraken_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    replay_group(&app, KRAKEN, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn connecting_binance_matches_the_recording(app: Application) -> laravel::Result<()> {
    // Binance's 429s are retried after a backoff; PHP's fixture skips it.
    let _pauses = sleep::fake();
    replay_group(&app, BINANCE, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_binance_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    replay_group(&app, BINANCE, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn connecting_coinbase_matches_the_recording(app: Application) -> laravel::Result<()> {
    // Coinbase's 429s are retried after a backoff; PHP's fixture skips it.
    let _pauses = sleep::fake();
    replay_group(&app, COINBASE, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_coinbase_behind_the_plan_gate_matches_the_recording(app: Application) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    replay_group(&app, COINBASE, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn connecting_interactive_brokers_matches_the_recording(app: Application) -> laravel::Result<()> {
    // PHP fakes `Sleep` too: IB's polls follow each other at once.
    let _pauses = sleep::fake();
    replay_group(&app, INTERACTIVE_BROKERS, 0).await
}

#[laravel::test(app = with_subscriptions)]
async fn connecting_interactive_brokers_behind_the_plan_gate_matches_the_recording(
    app: Application,
) -> laravel::Result<()> {
    let _pauses = sleep::fake();
    replay_group(&app, INTERACTIVE_BROKERS, 1).await
}
