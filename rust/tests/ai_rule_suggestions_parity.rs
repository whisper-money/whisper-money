//! The AI rule suggestions over the steps `fixtures/ai-rule-suggestions.json` took on random users
//! (their availability, the groups and category options built for the model, and whole generation
//! runs), taken again here from the same rows, with each request given the answer recorded for the
//! same bytes. No provider is reached.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::support::{first_difference, replay, whole_floats_as_integers};
use app::enums::SuggestionRunStatus;
use app::models::{RuleSuggestion, SuggestionRun};
use app::services::ai::rule_suggestions::{self, aggregator, availability};
use laravel::db;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/ai-rule-suggestions.json");

const SETTINGS: [(&str, &str); 8] = [
    ("min_group_count", "AI_SUGGESTIONS_MIN_GROUP_COUNT"),
    ("max_groups_sent", "AI_SUGGESTIONS_MAX_GROUPS"),
    ("group_batch_size", "AI_SUGGESTIONS_GROUP_BATCH_SIZE"),
    ("confidence_floor", "AI_SUGGESTIONS_CONFIDENCE_FLOOR"),
    ("overbroad_fraction", "AI_SUGGESTIONS_OVERBROAD_FRACTION"),
    ("noise_token_fraction", "AI_SUGGESTIONS_NOISE_FRACTION"),
    ("eligibility_min_transactions", "AI_SUGGESTIONS_MIN_TRANSACTIONS"),
    ("throttle_days", "AI_SUGGESTIONS_THROTTLE_DAYS"),
];

/// The app with the configuration of the fixture's group `index`.
fn configured(index: usize) -> Application {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let group = &fixture["groups"][index];
    let mut config = app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/");
    for (key, env) in SETTINGS {
        let value: &'static str = Box::leak(group[key].to_string().into_boxed_str());
        config = config.with_env(env, value);
    }

    config.create()
}

fn defaults() -> Application {
    configured(0)
}

fn few_groups_in_pairs_held_to_a_high_floor() -> Application {
    configured(1)
}

fn single_groups_one_per_prompt() -> Application {
    configured(2)
}

fn no_floors_at_all() -> Application {
    configured(3)
}

/// A request's body with the categories offered to the model in one order, as nothing orders them:
/// MySQL returns them by the plan it picks. With its length, so that text the parsing would read
/// the same (an escaped character, a space) still tells two bodies apart.
fn settled(body: &str) -> (usize, String) {
    let Ok(mut parsed) = serde_json::from_str::<Value>(body) else {
        return (body.len(), body.to_owned());
    };
    if let Some(text) = parsed.pointer_mut("/input/0/content/0/text")
        && let Some(Ok(mut prompt)) = text.as_str().map(serde_json::from_str::<Value>)
    {
        sort_categories(&mut prompt);
        *text = prompt.to_string().into();
    }

    (body.len(), parsed.to_string())
}

fn sort_categories(value: &mut Value) {
    if let Some(categories) = value.get_mut("categories").and_then(Value::as_array_mut) {
        categories.sort_by_key(|category| category["id"].to_string());
    }
}

/// The recorded answers, by settled body, in the order they were given; and the requests the
/// recording doesn't have.
#[derive(Default)]
struct Answers {
    pending: HashMap<(usize, String), VecDeque<Value>>,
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

/// What is recorded of a run: its row and its suggestions, sorted by their matcher.
async fn run_state(run: &SuggestionRun) -> laravel::Result<Value> {
    let run = run.fresh().await?.expect("the run");
    let mut suggestions: Vec<RuleSuggestion> = RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id))
        .get()
        .await?;
    suggestions.sort_by_key(|suggestion| {
        format!(
            "{}|{}|{}",
            suggestion.match_field, suggestion.match_operator, suggestion.match_token
        )
    });

    Ok(json!({
        "status": serde_json::to_value(run.status)?,
        "transactions_considered": run.transactions_considered,
        "merchants_considered": run.merchants_considered,
        "suggestions_count": run.suggestions_count,
        "error": run.error,
        "suggestions": suggestions.iter().map(|suggestion| json!({
            "group_key": suggestion.group_key,
            "match_field": suggestion.match_field,
            "match_operator": suggestion.match_operator,
            "match_token": suggestion.match_token,
            "proposed_category_id": suggestion.proposed_category_id,
            "new_category_name": suggestion.new_category_name,
            "new_category_parent_id": suggestion.new_category_parent_id,
            "new_category_direction": suggestion.new_category_direction,
            "confidence": suggestion.confidence.to_string(),
            "group_size": suggestion.group_size,
            "sample_descriptions": suggestion.sample_descriptions,
            "status": suggestion.status,
        })).collect::<Vec<_>>(),
    }))
}

fn compared(label: &str, mut rust: Value, mut recorded: Value, mismatches: &mut Vec<String>) {
    whole_floats_as_integers(&mut rust);
    whole_floats_as_integers(&mut recorded);
    if let Some(difference) = first_difference(label, &rust, &recorded) {
        mismatches.push(difference);
    }
}

#[derive(Default)]
struct Tally {
    steps: usize,
    runs: usize,
    requests: usize,
    mismatches: Vec<String>,
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);

    let answers = Arc::new(Mutex::new(Answers::default()));
    let shared = Arc::clone(&answers);
    let _http = http::fake().with("*", move |request: &Request| {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let mut answers = shared.lock().expect("the answers");
        match answers.pending.get_mut(&settled(&body)).and_then(VecDeque::pop_front) {
            Some(response) => answer(&response),
            None => {
                answers.unexpected.push(format!(
                    "{} {}",
                    request.url(),
                    body.chars().take(600).collect::<String>()
                ));
                http::response().status(418).into()
            }
        }
    });
    let mut tally = Tally::default();

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        // Each scenario was recorded alone: MySQL reads the uncategorized rows (unordered) by the
        // plan their own count picks, so another scenario's rows would reorder the groups and
        // samples.
        db::default_connection()?
            .query(db::AssertSqlSafe("DELETE FROM transactions".to_owned()))
            .unprepared()
            .await?;
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            tally.steps += 1;
            let label = format!("group {index}, scenario {number}, step {step_number} ({})", step["op"]);
            let result = match step["op"].as_str() {
                Some("availability") => json!({
                    "count": availability::transaction_count(user_id).await?,
                    "eligible": availability::is_eligible(user_id).await?,
                    "throttled_until": availability::throttled_until(user_id).await?.map(|until| until.to_string()),
                }),
                Some("aggregate") => json!({
                    "groups": aggregator::groups_for(user_id).await?,
                    "categories": aggregator::category_options(user_id).await?,
                }),
                _ => {
                    tally.runs += 1;
                    {
                        let mut answers = answers.lock().expect("the answers");
                        *answers = Answers::default();
                        for exchange in step["exchanges"].as_array().expect("exchanges") {
                            tally.requests += 1;
                            answers
                                .pending
                                .entry(settled(exchange["body"].as_str().expect("a body")))
                                .or_default()
                                .push_back(exchange["response"].clone());
                        }
                    }
                    let run = create!(SuggestionRun {
                        user_id: user_id,
                        status: SuggestionRunStatus::Pending,
                    })
                    .await?;
                    let run = rule_suggestions::run(run).await?;

                    {
                        let answers = answers.lock().expect("the answers");
                        for sent in &answers.unexpected {
                            tally
                                .mismatches
                                .push(format!("{label}: the app sent what the recording didn't: {sent}"));
                        }
                        for ((_, body), left) in &answers.pending {
                            if !left.is_empty() {
                                let body: String = body.chars().take(600).collect();
                                tally
                                    .mismatches
                                    .push(format!("{label}: the recording sent {} more of {body}", left.len()));
                            }
                        }
                    }

                    run_state(&run).await?
                }
            };
            let (mut rust, mut recorded) = (result, step["result"].clone());
            sort_categories(&mut rust);
            sort_categories(&mut recorded);
            compared(&label, rust, recorded, &mut tally.mismatches);
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(tally.runs >= 20, "only {} runs compared", tally.runs);
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches in {} steps ({} runs, {} requests):\n{}",
        tally.mismatches.len(),
        tally.steps,
        tally.runs,
        tally.requests,
        tally.mismatches.join("\n")
    );
}

#[laravel::test(app = defaults)]
async fn the_default_settings_suggest_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

#[laravel::test(app = few_groups_in_pairs_held_to_a_high_floor)]
async fn few_groups_in_pairs_held_to_a_high_floor_suggest_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = single_groups_one_per_prompt)]
async fn single_transaction_groups_one_per_prompt_suggest_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 2).await?);

    Ok(())
}

#[laravel::test(app = no_floors_at_all)]
async fn no_floors_at_all_suggest_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 3).await?);

    Ok(())
}
