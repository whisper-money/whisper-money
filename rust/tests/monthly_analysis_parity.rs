//! The monthly summary's analysis against PHP: the readers `fixtures/ai-monthly-analysis-by-php.php`
//! had `AnalysisWriter::write()` run for, run again here with each request answered as PHP's fake
//! answered the same bytes. No provider is reached.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use app::models::{MonthlySummary, User};
use app::services::ai::client::AiError;
use app::services::monthly_summary::analysis;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::first_difference;

mod support;

const FIXTURE: &str = include_str!("fixtures/ai-monthly-analysis-by-php.json");

/// The app with the configuration of the fixture's group `index`.
fn configured(index: usize) -> Application {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let group = &fixture["groups"][index];
    let setting = |key: &str| -> &'static str {
        let value = match &group[key] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        Box::leak(value.into_boxed_str())
    };

    app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .with_env("AI_MONTHLY_SUMMARY_PROVIDER", "gemini")
        .with_env("AI_MONTHLY_SUMMARY_ENABLED", setting("enabled"))
        .with_env("AI_MONTHLY_SUMMARY_ATTEMPTS", setting("attempts"))
        .with_env("AI_MONTHLY_SUMMARY_MAX_LENGTH", setting("max_length"))
        .with_env("AI_MONTHLY_SUMMARY_TIMEOUT", setting("timeout"))
        .with_env("AI_MONTHLY_SUMMARY_MODEL", setting("model"))
        .create()
}

fn three_attempts() -> Application {
    configured(0)
}

fn one_attempt_on_another_model() -> Application {
    configured(1)
}

fn two_attempts_and_a_short_bound() -> Application {
    configured(2)
}

fn switched_off() -> Application {
    configured(3)
}

/// The answers PHP's fake gave, by body, in the order it gave them; and the requests PHP never got.
#[derive(Default)]
struct Answers {
    pending: HashMap<String, VecDeque<Value>>,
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
    readers: usize,
    requests: usize,
    written: usize,
    held: usize,
    mismatches: Vec<String>,
}

/// The reader and summary PHP made, read back from the database as the send reads them.
async fn reader_and_summary(case: &Value) -> laravel::Result<(User, MonthlySummary)> {
    let reader = &case["reader"];
    let mut user = create!(User::factory().onboarded() {
        locale: reader["locale"].as_str().map(str::to_owned),
        format_locale: reader["format_locale"].as_str().map(str::to_owned),
        currency_code: reader["currency_code"].as_str().expect("a currency"),
    })
    .await?;
    if reader["consents"].as_bool().unwrap_or_default() {
        user.record_ai_consent().await?;
    }
    let space = user.active_space().await?;
    let payload: Value = serde_json::from_str(case["payload"].as_str().expect("a payload"))?;
    let summary = create!(MonthlySummary::factory() {
        user_id: user.id,
        space_id: space.id,
        period: case["period"].as_str().expect("a period"),
        payload: payload,
        ai_analysis: case["existing"].as_str().map(str::to_owned),
    })
    .await?;

    Ok((user, MonthlySummary::find_or_fail(summary.id).await?))
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-05T10:00:00Z".parse::<Timestamp>()?);

    let answers = Arc::new(Mutex::new(Answers::default()));
    let shared = Arc::clone(&answers);
    let _http = http::fake().with("*", move |request: &Request| {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let mut answers = shared.lock().expect("the answers");
        match answers.pending.get_mut(&body).and_then(VecDeque::pop_front) {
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

    for (number, case) in group["cases"].as_array().expect("cases").iter().enumerate() {
        tally.readers += 1;
        let label = format!("group {index}, reader {number}");
        {
            let mut answers = answers.lock().expect("the answers");
            *answers = Answers::default();
            for exchange in case["exchanges"].as_array().expect("exchanges") {
                tally.requests += 1;
                answers
                    .pending
                    .entry(exchange["body"].as_str().expect("a body").to_owned())
                    .or_default()
                    .push_back(exchange["response"].clone());
            }
        }
        let (user, mut summary) = reader_and_summary(case).await?;

        let outcome = match analysis::write(&mut summary, &user).await {
            Ok(returned) => json!({ "returned": returned }),
            Err(error) if error.downcast_ref::<AiError>().is_some_and(AiError::is_transient) => {
                json!({ "thrown": "transient" })
            }
            Err(error) => return Err(error),
        };
        let stored = MonthlySummary::find_or_fail(summary.id).await?;
        tally.written += usize::from(stored.ai_analysis.is_some() && case["existing"].is_null());
        tally.held += usize::from(outcome.get("thrown").is_some());

        let php = json!({
            "outcome": case.get("returned").map_or_else(
                || json!({ "thrown": case["thrown"] }),
                |returned| json!({ "returned": returned }),
            ),
            "stored": case["stored"],
            "generated": case["generated"],
        });
        let rust = json!({
            "outcome": outcome,
            "stored": stored.ai_analysis,
            "generated": stored.ai_generated_at.is_some(),
        });
        if let Some(difference) = first_difference(&label, &rust, &php) {
            tally.mismatches.push(difference);
        }

        let answers = answers.lock().expect("the answers");
        for sent in &answers.unexpected {
            tally
                .mismatches
                .push(format!("{label}: Rust sent what PHP didn't: {sent}"));
        }
        for (body, left) in &answers.pending {
            if !left.is_empty() {
                let body: String = body.chars().take(600).collect();
                tally
                    .mismatches
                    .push(format!("{label}: PHP sent {} more of {body}", left.len()));
            }
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches for {} readers ({} requests, {} written, {} held):\n{}",
        tally.mismatches.len(),
        tally.readers,
        tally.requests,
        tally.written,
        tally.held,
        tally.mismatches.join("\n")
    );
}

#[laravel::test(app = three_attempts)]
async fn three_attempts_write_as_in_php(app: Application) -> laravel::Result<()> {
    let tally = replay_group(&app, 0).await?;
    assert_matches(&tally);
    assert!(tally.written > 0 && tally.requests > 0);

    Ok(())
}

#[laravel::test(app = one_attempt_on_another_model)]
async fn one_attempt_on_another_model_writes_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = two_attempts_and_a_short_bound)]
async fn two_attempts_and_a_short_bound_write_as_in_php(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 2).await?);

    Ok(())
}

#[laravel::test(app = switched_off)]
async fn switched_off_writes_nothing_as_in_php(app: Application) -> laravel::Result<()> {
    let tally = replay_group(&app, 3).await?;
    assert_matches(&tally);
    assert_eq!(tally.requests, 0);

    Ok(())
}
