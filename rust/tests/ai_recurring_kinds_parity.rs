//! The AI telling subscriptions from fixed costs against PHP: what
//! `fixtures/ai-recurring-kinds-by-php.php` made of the users of `forecast-recurring-by-php.json`,
//! made again here from the same rows at the same instants, Jev given the answer PHP's request got
//! for the same bytes, comparing each run's count, the requests it sent and the kinds it left. No
//! provider is reached.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use app::models::User;
use app::services::ai::recurring_kinds;
use laravel::db;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

const FIXTURE: &str = include_str!("fixtures/ai-recurring-kinds-by-php.json");
const SCENARIOS: &str = include_str!("fixtures/forecast-recurring-by-php.json");

/// The app with the confidence bar of the fixture's group `index`.
fn configured(index: usize) -> Application {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let confidence: &'static str = Box::leak(fixture["groups"][index]["confidence"].to_string().into_boxed_str());

    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "fixture-key")
        .with_env("TYPESAFE_MODEL", "jev-latest")
        .with_env("TYPESAFE_CONCURRENCY", "20")
        .with_env("AI_CATEGORIZATION_RECURRING_KIND_CONFIDENCE", confidence)
        .create()
}

fn the_default_bar() -> Application {
    configured(0)
}

fn a_low_bar() -> Application {
    configured(1)
}

fn a_high_bar() -> Application {
    configured(2)
}

fn no_bar() -> Application {
    configured(3)
}

/// The answers PHP's requests got, by URL and body, and what Rust sent that PHP didn't.
#[derive(Default)]
struct Answers {
    pending: HashMap<(String, String), VecDeque<Value>>,
    unexpected: Vec<String>,
}

fn answer(response: &Value) -> FakeHandler {
    if response == "connection" {
        return http::failed_connection();
    }
    http::response()
        .status(u16::try_from(response["status"].as_u64().expect("a status")).expect("a status code"))
        .body(response["body"].as_str().expect("a body").to_owned())
        .into()
}

#[derive(Default)]
struct Tally {
    runs: usize,
    requests: usize,
    classified: u64,
    mismatches: Vec<String>,
}

/// The kinds stored for the user, by charge key.
async fn kinds(user_id: Uuid) -> laravel::Result<Value> {
    let text: Option<String> = db::default_connection()?
        .query(db::AssertSqlSafe(format!(
            "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('space_id', space_id, 'charge_key', charge_key, 'kind', kind, \
             'source', source)) AS CHAR), '[]') FROM forecast_recurring_kinds WHERE user_id = '{user_id}'"
        )))
        .scalar()
        .await?;
    let rows: Option<Value> = text.map(|text| serde_json::from_str(&text)).transpose()?;

    Ok(by_charge_key(rows.unwrap_or_else(|| json!([]))))
}

fn by_charge_key(mut rows: Value) -> Value {
    if let Some(rows) = rows.as_array_mut() {
        rows.sort_by_key(|row| row["charge_key"].as_str().unwrap_or_default().to_owned());
    }
    rows
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let scenarios: Vec<Value> = serde_json::from_str(SCENARIOS)?;
    let answers = Arc::new(Mutex::new(Answers::default()));
    let shared = Arc::clone(&answers);
    let _jev = http::fake().with("*", move |request: &Request| {
        let key = (
            request.url().to_owned(),
            String::from_utf8_lossy(request.body()).into_owned(),
        );
        let mut answers = shared.lock().expect("the answers");
        match answers.pending.get_mut(&key).and_then(VecDeque::pop_front) {
            Some(response) => answer(&response),
            None => {
                answers
                    .unexpected
                    .push(format!("{} {}", key.0, key.1.chars().take(400).collect::<String>()));
                http::response().status(418).into()
            }
        }
    });
    let mut tally = Tally::default();

    for run in fixture["groups"][index]["runs"].as_array().expect("runs") {
        let number = usize::try_from(run["scenario"].as_u64().expect("a scenario"))?;
        let scenario = &scenarios[number];
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let space_id: Uuid = scenario["space"].as_str().expect("a space").parse()?;

        for step in run["steps"].as_array().expect("steps") {
            let label = format!("group {index}, scenario {number}, {}", step["now"]);
            app.travel_to(step["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            if step["forget"] == true {
                db::table("forecast_recurring_kinds")
                    .filter(db::col("user_id").eq(user_id))
                    .filter(db::col("source").eq("ai"))
                    .delete()
                    .await?;
            }
            {
                let mut answers = answers.lock().expect("the answers");
                *answers = Answers::default();
                for exchange in step["exchanges"].as_array().expect("exchanges") {
                    let key = (
                        exchange["url"].as_str().expect("a url").to_owned(),
                        exchange["body"].as_str().expect("a body").to_owned(),
                    );
                    answers
                        .pending
                        .entry(key)
                        .or_default()
                        .push_back(exchange["response"].clone());
                }
            }

            let user = User::find(user_id).await?.expect("the user");
            let count = recurring_kinds::classify(&user, space_id).await?;
            tally.runs += 1;
            tally.requests += step["exchanges"].as_array().map_or(0, Vec::len);
            tally.classified += step["count"].as_u64().unwrap_or_default();
            if let Some(difference) = first_difference(
                &label,
                &json!({ "count": count, "kinds": kinds(user_id).await? }),
                &json!({ "count": step["count"], "kinds": by_charge_key(step["kinds"].clone()) }),
            ) {
                tally.mismatches.push(difference);
            }

            let answers = answers.lock().expect("the answers");
            for sent in &answers.unexpected {
                tally
                    .mismatches
                    .push(format!("{label}: Rust sent what PHP didn't: {sent}"));
            }
            for ((url, body), left) in &answers.pending {
                if !left.is_empty() {
                    let body: String = body.chars().take(400).collect();
                    tally
                        .mismatches
                        .push(format!("{label}: PHP sent {} more of {url} {body}", left.len()));
                }
            }
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(tally.runs >= 40, "only {} runs compared", tally.runs);
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches over {} runs:\n{}",
        tally.mismatches.len(),
        tally.runs,
        tally.mismatches.join("\n")
    );
    eprintln!(
        "{} runs, {} requests to Jev, {} charges classified: 0 mismatches",
        tally.runs, tally.requests, tally.classified
    );
}

#[laravel::test(app = the_default_bar)]
async fn the_default_bar_classifies_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

#[laravel::test(app = a_low_bar)]
async fn a_low_bar_classifies_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = a_high_bar)]
async fn a_high_bar_classifies_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 2).await?);

    Ok(())
}

#[laravel::test(app = no_bar)]
async fn no_bar_classifies_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 3).await?);

    Ok(())
}
