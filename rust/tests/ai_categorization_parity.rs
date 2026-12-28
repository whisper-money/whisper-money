//! The AI categorization over the steps `fixtures/ai-categorization.json` took on random users (a
//! handful of their transactions categorized, or a backfill over all they left uncategorized),
//! taken again here from the same rows, with each request given the answer recorded for the same
//! bytes. Each step's outcomes, the retries it queued, the requests it sent and the user's rules
//! and transactions after it are compared. No provider is reached.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::support::{first_difference, replay, whole_floats_as_integers};
use app::jobs::ai::RetryTransientAiCategorizationJob;
use app::models::{Transaction, User};
use app::services::ai::categorization::{self, BackfillProgress, CategorizationOutcome, ProgressSink};
use laravel::db;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::lottery::Lottery;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/ai-categorization.json");

fn configured(batch: &'static str, ratio: &'static str, typesafe: bool) -> Application {
    let config = app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_CATEGORIZATION_GROUP_BATCH_SIZE", batch)
        .with_env("AI_CATEGORIZATION_JEV_RATIO", ratio);
    if typesafe {
        config.with_env("TYPESAFE_API_KEY", "fixture-key").create()
    } else {
        config.create()
    }
}

fn gemini_in_chunks_of_50() -> Application {
    configured("50", "0", false)
}

fn jev_for_everything_in_chunks_of_3() -> Application {
    configured("3", "1", true)
}

fn half_on_jev_in_chunks_of_2() -> Application {
    configured("2", "0.5", true)
}

fn a_ratio_without_a_key_in_chunks_of_1() -> Application {
    configured("1", "0.4", false)
}

/// The recorded answers, by URL and body, in the order they were given; and the requests the
/// recording doesn't have.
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

/// What a backfill reports along the way.
struct Recorded(Vec<Value>);

impl ProgressSink for Recorded {
    async fn report(&mut self, progress: BackfillProgress) -> laravel::Result<()> {
        self.0
            .push(json!([progress.processed, progress.total, progress.applied]));
        Ok(())
    }
}

fn outcomes(outcomes: &[CategorizationOutcome]) -> Value {
    outcomes
        .iter()
        .map(|outcome| {
            json!({
                "ref": outcome.transaction.id,
                "category": outcome.category_id,
                "confidence": outcome.confidence,
                "merchant_unambiguous": outcome.merchant_unambiguous,
                "applied": outcome.applied,
            })
        })
        .collect()
}

async fn snapshot(sql: &str, user_id: Uuid) -> laravel::Result<Value> {
    let sql = sql.replace('?', &format!("'{user_id}'"));
    let text: String = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar()
        .await?
        .expect("a snapshot");
    let state: Value = serde_json::from_str(&text)?;
    let mut rules = state["rules"].as_array().cloned().unwrap_or_default();
    rules.sort_by_key(|rule| rule["priority"].as_i64());
    let mut transactions = state["transactions"].as_array().cloned().unwrap_or_default();
    transactions.sort_by_key(|row| row["id"].as_str().unwrap_or_default().to_owned());

    Ok(json!({ "rules": rules, "transactions": transactions, "corrections": state["corrections"] }))
}

fn compared(label: &str, mut rust: Value, mut recorded: Value, mismatches: &mut Vec<String>) {
    whole_floats_as_integers(&mut rust);
    whole_floats_as_integers(&mut recorded);
    if let Some(difference) = first_difference(label, &rust, &recorded) {
        mismatches.push(difference);
    }
}

/// Replays the scenarios of the fixture's group `index`, which must run with the configuration of
/// the app at hand: the number of steps compared, and the mismatches.
async fn replay_group(app: &Application, index: usize) -> laravel::Result<(usize, Vec<String>)> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let sql = fixture["snapshot_sql"].as_str().expect("the snapshot query");
    let group = &fixture["groups"][index];
    let config = laravel::config().section::<app::config::ai::AiCategorization>().clone();
    assert_eq!(
        json!(config.group_batch_size),
        group["batch"],
        "the app's chunk size is the group's"
    );

    let answers = Arc::new(Mutex::new(Answers::default()));
    let shared = Arc::clone(&answers);
    let _http = http::fake().with("*", move |request: &Request| {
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
    let queue = queue::fake();
    let (mut steps, mut mismatches) = (0, Vec::new());

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let draws: Vec<bool> = scenario["draws"]
            .as_array()
            .expect("draws")
            .iter()
            .map(|draw| draw.as_bool().expect("a draw"))
            .collect();
        app.scope(async || Lottery::fix(draws)).await;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let user = User::find(user_id).await?.expect("the user");

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let label = format!("group {index}, scenario {number}, step {step_number} ({})", step["op"]);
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

            let result = if step["op"] == "run" {
                let mut chosen = Vec::new();
                for id in step["ids"].as_array().expect("ids") {
                    let id: Uuid = id.as_str().expect("an id").parse()?;
                    chosen.push(Transaction::find(id).await?.expect("the transaction"));
                }
                outcomes(&categorization::run(&user, chosen).await?)
            } else {
                let mut recorded = Recorded(Vec::new());
                let reached = categorization::backfill(&user, &mut recorded, None).await?;
                json!({
                    "progress": recorded.0,
                    "reached": { "processed": reached.processed, "total": reached.total, "applied": reached.applied },
                })
            };
            compared(&label, result, step["result"].clone(), &mut mismatches);

            let retries = queue
                .pushed::<RetryTransientAiCategorizationJob>()
                .iter()
                .filter(|pushed| pushed.user.id == user_id)
                .count();
            compared(
                &format!("{label} retries"),
                json!(retries),
                step["retries"].clone(),
                &mut mismatches,
            );

            {
                let answers = answers.lock().expect("the answers");
                for sent in &answers.unexpected {
                    mismatches.push(format!("{label}: the app sent what the recording didn't: {sent}"));
                }
                for ((url, body), left) in &answers.pending {
                    if !left.is_empty() {
                        let body: String = body.chars().take(400).collect();
                        mismatches.push(format!(
                            "{label}: the recording sent {} more of {url} {body}",
                            left.len()
                        ));
                    }
                }
            }

            let state = snapshot(sql, user_id).await?;
            compared(&format!("{label} state"), state, step["state"].clone(), &mut mismatches);
        }
    }

    Ok((steps, mismatches))
}

fn assert_matches((steps, mismatches): (usize, Vec<String>)) {
    assert!(steps >= 20, "only {steps} steps compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches in {steps} steps:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[laravel::test(app = gemini_in_chunks_of_50)]
async fn gemini_categorizes_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(replay_group(&app, 0).await?);

    Ok(())
}

#[laravel::test(app = jev_for_everything_in_chunks_of_3)]
async fn jev_categorizes_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = half_on_jev_in_chunks_of_2)]
async fn a_split_between_jev_and_gemini_categorizes_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(replay_group(&app, 2).await?);

    Ok(())
}

#[laravel::test(app = a_ratio_without_a_key_in_chunks_of_1)]
async fn a_jev_ratio_without_a_key_stays_on_gemini_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(replay_group(&app, 3).await?);

    Ok(())
}
