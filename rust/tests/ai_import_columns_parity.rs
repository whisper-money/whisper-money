//! The AI's column-mapping suggestions: the calls `fixtures/ai-import-columns.json` made of random
//! users to `POST /api/import/column-suggestions`, made again here from the same rows, Jev giving
//! the answer recorded for the same bytes, comparing each response and the requests sent. No
//! provider is reached.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::support::{first_difference, replay, whole_floats_as_integers};
use app::models::User;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/ai-import-columns.json");

/// The app with the configuration of the fixture's group `index`.
fn configured(index: usize) -> Application {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let group = &fixture["groups"][index];
    let setting = |key: &str| -> &'static str { Box::leak(group[key].to_string().into_boxed_str()) };

    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .with_env("TYPESAFE_API_KEY", "fixture-key")
        .with_env("TYPESAFE_MODEL", "jev-latest")
        .with_env("AI_IMPORT_MAPPING_MIN_CONFIDENCE", setting("min_confidence"))
        .with_env("AI_IMPORT_MAPPING_ATTEMPTS", setting("attempts"))
        .with_env("AI_IMPORT_MAPPING_ENABLED", setting("enabled"))
        .create()
}

fn the_default_bar() -> Application {
    configured(0)
}

fn a_high_bar_and_three_attempts() -> Application {
    configured(1)
}

fn no_bar_and_one_attempt() -> Application {
    configured(2)
}

fn switched_off() -> Application {
    configured(3)
}

/// The recorded answers, by URL and body, and what was sent that the recording doesn't have.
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
    users: usize,
    calls: usize,
    statuses: HashMap<u16, usize>,
    suggested: usize,
    cached: usize,
    requests_to_jev: usize,
    mismatches: Vec<String>,
}

fn compared(label: &str, mut rust: Value, mut recorded: Value, mismatches: &mut Vec<String>) {
    whole_floats_as_integers(&mut rust);
    whole_floats_as_integers(&mut recorded);
    if let Some(difference) = first_difference(label, &rust, &recorded) {
        mismatches.push(difference);
    }
}

/// Replays the calls of the fixture's group `index`, which must run with the configuration of the
/// app at hand.
async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    replay(&fixture["sql"]).await?;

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

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        replay(&scenario["sql"]).await?;
        tally.users += 1;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let user = User::find(user_id).await?.expect("the user");

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            let label = format!("group {index}, scenario {number}, step {step_number}");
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

            let response = app
                .post(step["uri"].as_str().expect("a uri"))
                .acting_as(&user)
                .header("Accept", "application/json")
                .json(step["body"].clone())
                .await;
            let recorded = &step["response"];
            tally.calls += 1;
            tally.requests_to_jev += step["exchanges"].as_array().map_or(0, Vec::len);
            *tally
                .statuses
                .entry(u16::try_from(recorded["status"].as_u64().unwrap_or_default()).unwrap_or_default())
                .or_default() += 1;
            tally.suggested += usize::from(recorded["json"]["data"].is_object());
            tally.cached += usize::from(recorded["json"]["cached"] == true);
            compared(
                &label,
                json!({ "status": response.status().as_u16(), "json": response.json() }),
                recorded.clone(),
                &mut tally.mismatches,
            );

            let answers = answers.lock().expect("the answers");
            for sent in &answers.unexpected {
                tally
                    .mismatches
                    .push(format!("{label}: the app sent what the recording didn't: {sent}"));
            }
            for ((url, body), left) in &answers.pending {
                if !left.is_empty() {
                    let body: String = body.chars().take(400).collect();
                    tally.mismatches.push(format!(
                        "{label}: the recording sent {} more of {url} {body}",
                        left.len()
                    ));
                }
            }
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(tally.users >= 5, "only {} users compared", tally.users);
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches over {} calls:\n{}",
        tally.mismatches.len(),
        tally.calls,
        tally.mismatches.join("\n")
    );
    eprintln!(
        "{} users, {} calls (statuses {:?}), {} suggestions ({} from the cache), {} requests to Jev: 0 mismatches",
        tally.users, tally.calls, tally.statuses, tally.suggested, tally.cached, tally.requests_to_jev
    );
}

#[laravel::test(app = the_default_bar)]
async fn the_default_bar_suggests_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

#[laravel::test(app = a_high_bar_and_three_attempts)]
async fn a_high_bar_and_three_attempts_suggest_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = no_bar_and_one_attempt)]
async fn no_bar_and_one_attempt_suggest_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 2).await?);

    Ok(())
}

#[laravel::test(app = switched_off)]
async fn switched_off_refuses_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 3).await?);

    Ok(())
}
