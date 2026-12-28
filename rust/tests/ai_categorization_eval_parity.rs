//! `ai:categorization-eval` over the ledgers `fixtures/ai-categorization-eval.json` evaluated,
//! rebuilt here with the same ids and evaluated again, each request given the answer recorded for
//! the same bytes. The requests, the exit code, the CSV the run wrote and the token counts, costs
//! and errors it printed must all match. No provider is reached.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use app::enums::{CategoryCashflowDirection, CategorySource, CategoryType};
use app::models::{Account, AiConsent, Category, Transaction, User};
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::model::{create, update};
use laravel::storage;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::de::DeserializeOwned;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/ai-categorization-eval.json");

fn configured() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_CATEGORIZATION_PROVIDER", "gemini")
        .with_env("AI_CATEGORIZATION_MODEL", "gemini-2.5-flash")
        .with_env("AI_CATEGORIZATION_GROUP_BATCH_SIZE", "4")
        .with_env("TYPESAFE_API_KEY", "fixture-key")
        .with_env("TYPESAFE_MODEL", "jev-1.13.0")
        .create()
}

fn field<T: DeserializeOwned>(row: &Value, key: &str) -> T {
    serde_json::from_value(row[key].clone()).unwrap_or_else(|error| panic!("{key}: {error}"))
}

fn uuid(row: &Value, key: &str) -> Uuid {
    row[key]
        .as_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("{key}: a uuid"))
}

/// The recorded ledger, with its ids.
async fn rebuild(ledger: &Value) -> laravel::Result<()> {
    let mut accounts: HashMap<Uuid, Uuid> = HashMap::new();
    for user in ledger["users"].as_array().expect("users") {
        create!(User::factory() { id: uuid(user, "id"), email: user["email"].as_str().expect("an email") }).await?;
    }
    for consent in ledger["consents"].as_array().expect("consents") {
        let revoked_at = consent["revoked"]
            .as_bool()
            .unwrap_or_default()
            .then(|| laravel::now().timestamp());
        create!(AiConsent::factory() {
            id: uuid(consent, "id"),
            user_id: uuid(consent, "user_id"),
            version: consent["version"].as_str().expect("a version"),
            revoked_at: revoked_at,
        })
        .await?;
    }
    for category in ledger["categories"].as_array().expect("categories") {
        create!(Category::factory() {
            id: uuid(category, "id"),
            user_id: uuid(category, "user_id"),
            name: category["name"].as_str().expect("a name"),
            r#type: field::<CategoryType>(category, "type"),
            cashflow_direction: field::<CategoryCashflowDirection>(category, "cashflow_direction"),
            parent_id: category["parent_id"].as_str().map(|id| id.parse::<Uuid>().expect("a uuid")),
        })
        .await?;
    }
    for transaction in ledger["transactions"].as_array().expect("transactions") {
        let user_id = uuid(transaction, "user_id");
        let account_id = match accounts.get(&user_id) {
            Some(account_id) => *account_id,
            None => {
                let account = create!(Account::factory() { user_id: user_id }).await?;
                accounts.insert(user_id, account.id);
                account.id
            }
        };
        let deleted_at = transaction["deleted"]
            .as_bool()
            .unwrap_or_default()
            .then(|| laravel::now().timestamp());
        create!(Transaction::factory() {
            id: uuid(transaction, "id"),
            user_id: user_id,
            account_id: account_id,
            category_id: transaction["category_id"].as_str().map(|id| id.parse::<Uuid>().expect("a uuid")),
            category_source: Some(field::<CategorySource>(transaction, "category_source")),
            description: transaction["description"].as_str().expect("a description"),
            source_description: transaction["source_description"].as_str().map(str::to_owned),
            amount: field::<i64>(transaction, "amount"),
            currency_code: transaction["currency_code"].as_str().expect("a currency"),
            creditor_name: transaction["creditor_name"].as_str().map(str::to_owned),
            debtor_name: transaction["debtor_name"].as_str().map(str::to_owned),
            deleted_at: deleted_at,
        })
        .await?;
    }
    for user in ledger["users"].as_array().expect("users") {
        if user["deleted"].as_bool().unwrap_or_default() {
            let mut deleted = User::find(uuid(user, "id")).await?.expect("the user");
            update!(deleted {
                deleted_at: Some(laravel::now().timestamp())
            })
            .await?;
        }
    }

    Ok(())
}

fn command(options: &Value) -> String {
    let mut command = String::from("ai:categorization-eval --no-interaction");
    for backend in options["--backend"].as_array().into_iter().flatten() {
        command.push_str(&format!(" --backend={}", backend.as_str().expect("a backend")));
    }
    for option in ["--seed", "--sample", "--per-user", "--user", "--gemini-model"] {
        match &options[option] {
            Value::Null => {}
            Value::String(value) => command.push_str(&format!(" {option}={value}")),
            value => command.push_str(&format!(" {option}={value}")),
        }
    }

    command
}

fn reply(response: &Value) -> FakeHandler {
    if response == "connection" {
        return http::failed_connection();
    }
    http::response()
        .status(u16::try_from(response["status"].as_u64().expect("a status")).expect("a status code"))
        .body(response["body"].as_str().expect("a body").to_owned())
        .into()
}

/// The recorded replies, by request, in the order they were given; and the requests the recording
/// doesn't have.
#[derive(Default)]
struct Replies {
    pending: HashMap<(String, String), VecDeque<Value>>,
    unexpected: Vec<String>,
}

#[laravel::test(app = configured)]
async fn evaluations_send_and_score_as_recorded(app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let disk = storage::fake("local")?;
    let replies = Arc::new(Mutex::new(Replies::default()));
    let shared = Arc::clone(&replies);
    let _outbound = http::fake().with("*", move |request: &Request| {
        let key = (
            request.url().to_owned(),
            String::from_utf8_lossy(request.body()).into_owned(),
        );
        let mut replies = shared.lock().expect("the replies");
        match replies.pending.get_mut(&key).and_then(VecDeque::pop_front) {
            Some(response) => reply(&response),
            None => {
                replies
                    .unexpected
                    .push(format!("{} {}", key.0, key.1.chars().take(400).collect::<String>()));
                http::response().status(418).into()
            }
        }
    });
    let (mut mismatches, mut requests, mut rows) = (Vec::new(), 0, 0);
    let cases = fixture["cases"].as_array().expect("cases");

    for (number, case) in cases.iter().enumerate() {
        let label = format!("case {number}");
        app.travel_to(case["now"].as_str().expect("a time").parse::<Timestamp>()?);
        // Each recorded case was rolled back: start every case from the same empty ledger.
        laravel::db::query!("DELETE FROM ai_consents").delete().await?;
        laravel::db::query!("DELETE FROM transactions").delete().await?;
        // Leaves first: a parent deleted before its children would orphan them into duplicates.
        while laravel::db::query!(
            "DELETE FROM categories WHERE id NOT IN \
             (SELECT parent_id FROM (SELECT parent_id FROM categories WHERE parent_id IS NOT NULL) AS parents)"
        )
        .delete()
        .await?
            > 0
        {}
        laravel::db::query!("DELETE FROM accounts").delete().await?;
        laravel::db::query!("DELETE FROM users").delete().await?;
        rebuild(&case["ledger"]).await?;
        {
            let mut replies = replies.lock().expect("the replies");
            *replies = Replies::default();
            for exchange in case["exchanges"].as_array().expect("exchanges") {
                requests += 1;
                let key = (field::<String>(exchange, "url"), field::<String>(exchange, "body"));
                replies
                    .pending
                    .entry(key)
                    .or_default()
                    .push_back(exchange["reply"].clone());
            }
        }

        let ran = app.command(&command(&case["options"])).await;
        if u64::from(ran.exit_code()) != case["exit"].as_u64().unwrap_or_default() {
            mismatches.push(format!(
                "{label}: exit {} where the recorded one was {}",
                ran.exit_code(),
                case["exit"]
            ));
        }
        let output = format!("{}{}", ran.output(), ran.error_output());
        let printed = case["figures"].as_array().into_iter().chain(case["errors"].as_array());
        for figure in printed.flatten().filter_map(Value::as_str) {
            if !output.contains(figure) {
                mismatches.push(format!("{label}: the app printed no {figure}"));
            }
        }

        let folder = disk.path("ai-eval")?.expect("a local disk");
        let csv = std::fs::read_dir(&folder)
            .ok()
            .and_then(|mut entries| entries.next())
            .map(|entry| std::fs::read_to_string(entry.expect("a file").path()))
            .transpose()?;
        if csv.as_deref() != case["csv"].as_str() {
            mismatches.push(format!(
                "{label}: CSV\n{:?}\nwhere the recorded one was\n{:?}",
                csv, case["csv"]
            ));
        }
        rows += csv.map_or(0, |csv| csv.lines().count().saturating_sub(1));
        let _ = std::fs::remove_dir_all(&folder);

        let replies = replies.lock().expect("the replies");
        for sent in &replies.unexpected {
            mismatches.push(format!("{label}: the app sent what the recording didn't: {sent}"));
        }
        for ((url, body), left) in &replies.pending {
            if !left.is_empty() {
                mismatches.push(format!(
                    "{label}: the recording sent {} more to {url}: {}",
                    left.len(),
                    body.chars().take(400).collect::<String>()
                ));
            }
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} mismatches over {} cases ({requests} requests, {rows} CSV rows):\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.join("\n")
    );
    assert!(requests > 100 && rows > 100);

    Ok(())
}
