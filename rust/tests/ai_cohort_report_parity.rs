//! The AI cohort report over the signups `fixtures/ai-cohort-report.json` ran
//! `stats:ai-cohort-report` over, run again here with Gemini giving the recorded answers. The
//! prompt must match the recorded one byte for byte, the Discord post as JSON, and the baseline
//! left for the next run as JSON. No provider and no Discord is reached.

use std::sync::{Arc, Mutex};

use crate::support::first_difference;
use app::models::{Account, AiConsent, Subscription, Transaction, User};
use laravel::cache;
use laravel::db;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/ai-cohort-report.json");
const BASELINE: &str = "report_summary_baseline:ai-cohort-report";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture")
}

/// The app with the configuration of the fixture's group `index`.
fn configured(index: usize) -> Application {
    let group = fixture()["groups"][index].clone();
    let leak = |value: String| -> &'static str { Box::leak(value.into_boxed_str()) };
    let text = |key: &str| leak(group[key].as_str().unwrap_or_default().to_owned());
    let excluded: Vec<&str> = group["excluded"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();

    app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_REPORTS_PROVIDER", "gemini")
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .with_env("PRESS_EMAIL", "prensa@whisper.money")
        .with_env("SUBSCRIPTIONS_ENABLED", leak(group["subscriptions"].to_string()))
        .with_env("AI_SUGGESTIONS_MIN_TRANSACTIONS", leak(group["threshold"].to_string()))
        .with_env("AI_SUGGESTIONS_REPORT_EXCLUDED_EMAILS", leak(excluded.join(",")))
        .with_env("AI_SUGGESTIONS_REPORT_WEEKS", leak(group["weeks"].to_string()))
        .with_env("DISCORD_WEBHOOK_URL", text("webhook"))
        .with_env("DISCORD_AI_COHORT_WEBHOOK_URL", text("cohort_webhook"))
        .with_env("AI_REPORTS_MODEL", text("model"))
        .with_env("AI_REPORTS_TIMEOUT", leak(group["timeout"].to_string()))
        .create()
}

fn sixteen_weeks_to_a_dedicated_channel() -> Application {
    configured(0)
}

fn six_weeks_with_staff_excluded_to_the_default_channel() -> Application {
    configured(1)
}

fn three_weeks_without_a_channel() -> Application {
    configured(2)
}

fn subscriptions_switched_off() -> Application {
    configured(3)
}

fn at(value: &Value) -> Option<Timestamp> {
    let text = value.as_str()?;

    Some(format!("{}Z", text.replace(' ', "T")).parse().expect("a time"))
}

/// The answer recorded for Gemini.
fn answer(response: &Value) -> FakeHandler {
    if response == "connection" {
        return http::failed_connection();
    }
    http::response()
        .status(u16::try_from(response["status"].as_u64().expect("a status")).expect("a status code"))
        .body(response["body"].as_str().expect("a body").to_owned())
        .into()
}

/// The recorded users, with their transactions, subscriptions and consents.
async fn sign_up(users: &Value) -> laravel::Result<()> {
    for spec in users.as_array().expect("users") {
        let user = create!(User::factory() {
            email: spec["email"].as_str().expect("an email"),
            created_at: at(&spec["created_at"]),
            last_active_at: at(&spec["last_active_at"]),
            deleted_at: at(&spec["deleted_at"]),
        })
        .await?;
        let account = create!(Account::factory() { user_id: user.id }).await?;
        for transaction in spec["transactions"].as_array().into_iter().flatten() {
            let deleted_at = if transaction["deleted"] == true {
                Some(laravel::now().timestamp())
            } else {
                None
            };
            create!(Transaction::factory() {
                user_id: user.id,
                account_id: account.id,
                created_at: at(&transaction["created_at"]),
                deleted_at: deleted_at,
            })
            .await?;
        }
        for subscription in spec["subscriptions"].as_array().into_iter().flatten() {
            Subscription::create()
                .user(&user)
                .r#type("default")
                .stripe_id(format!("sub_{}", laravel::str::random(12)))
                .stripe_status(subscription["status"].as_str().expect("a status"))
                .stripe_price("price_test")
                .created_at(at(&subscription["created_at"]).expect("a time"))
                .await?;
        }
        if let Some(accepted_at) = at(&spec["consent_at"]) {
            create!(AiConsent::factory() { user_id: user.id, accepted_at: accepted_at }).await?;
        }
    }

    Ok(())
}

/// Takes the previous case's users and consents out of the figures: each case was recorded on its
/// own.
async fn forget_the_previous_case() -> laravel::Result<()> {
    db::query!(
        "UPDATE users SET email = CONCAT('gone-', id, '@example.test'), deleted_at = COALESCE(deleted_at, NOW())"
    )
    .update()
    .await?;
    db::query!("DELETE FROM ai_consents").delete().await?;
    cache::forget(BASELINE).await?;

    Ok(())
}

#[derive(Default)]
struct Tally {
    cases: usize,
    prompts: usize,
    posts: usize,
    mismatches: Vec<String>,
}

/// One request as it is compared with the recorded one: the prompt as bytes, a post as JSON.
fn comparable(url: &str, body: &str) -> Value {
    if url.contains("discord.test") {
        serde_json::json!({ "url": url, "post": serde_json::from_str::<Value>(body).unwrap_or(Value::Null) })
    } else {
        serde_json::json!({ "url": url, "body": body })
    }
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture = fixture();
    let group = &fixture["groups"][index];
    let current_answer = Arc::new(Mutex::new(Value::Null));
    let shared = Arc::clone(&current_answer);
    let outbound = http::fake().with("*", move |request: &Request| {
        if request.url().contains("discord.test") {
            return http::response().status(204).into();
        }
        answer(&shared.lock().expect("the answer"))
    });
    let mut tally = Tally::default();

    for (number, case) in group["cases"].as_array().expect("cases").iter().enumerate() {
        tally.cases += 1;
        let label = format!("group {index}, case {number}");
        forget_the_previous_case().await?;
        app.travel_to(case["now"].as_str().expect("a time").parse::<Timestamp>()?);
        sign_up(&case["users"]).await?;
        if !case["baseline"].is_null() {
            cache::put(BASELINE, case["baseline"].clone(), (70 * 24).hours()).await?;
        }
        *current_answer.lock().expect("the answer") = case["answer"].clone();
        let sent_before = outbound.sent().len();

        let mut command = String::from("stats:ai-cohort-report");
        if let Some(weeks) = case["weeks"].as_i64() {
            command.push_str(&format!(" --weeks={weeks}"));
        }
        if case["no_discord"] == true {
            command.push_str(" --no-discord");
        }
        let exit = app.command(&command).await.exit_code();

        let rust_requests: Vec<Value> = outbound.sent()[sent_before..]
            .iter()
            .map(|request| comparable(request.url(), &String::from_utf8_lossy(request.body())))
            .collect();
        let recorded_requests: Vec<Value> = case["exchanges"]
            .as_array()
            .expect("exchanges")
            .iter()
            .map(|exchange| {
                comparable(
                    exchange["url"].as_str().unwrap_or_default(),
                    exchange["body"].as_str().unwrap_or_default(),
                )
            })
            .collect();
        tally.prompts += recorded_requests
            .iter()
            .filter(|request| request.get("body").is_some())
            .count();
        tally.posts += recorded_requests
            .iter()
            .filter(|request| request.get("post").is_some())
            .count();

        let rust = serde_json::json!({
            "exit": exit,
            "requests": rust_requests,
            "baseline_after": cache::get::<Value>(BASELINE).await?,
        });
        let recorded = serde_json::json!({
            "exit": case["exit"],
            "requests": recorded_requests,
            "baseline_after": case["baseline_after"],
        });
        if let Some(difference) = first_difference(&label, &rust, &recorded) {
            tally.mismatches.push(difference);
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches for {} cases ({} prompts, {} posts):\n{}",
        tally.mismatches.len(),
        tally.cases,
        tally.prompts,
        tally.posts,
        tally.mismatches.join("\n")
    );
}

#[laravel::test(app = sixteen_weeks_to_a_dedicated_channel)]
async fn sixteen_weeks_to_a_dedicated_channel_post_as_recorded(app: Application) -> laravel::Result<()> {
    let tally = replay_group(&app, 0).await?;
    assert_matches(&tally);
    assert!(tally.prompts > 0 && tally.posts > 0);

    Ok(())
}

#[laravel::test(app = six_weeks_with_staff_excluded_to_the_default_channel)]
async fn six_weeks_with_staff_excluded_to_the_default_channel_post_as_recorded(
    app: Application,
) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = three_weeks_without_a_channel)]
async fn three_weeks_without_a_channel_post_nothing_as_recorded(app: Application) -> laravel::Result<()> {
    let tally = replay_group(&app, 2).await?;
    assert_matches(&tally);
    assert_eq!(tally.posts, 0);

    Ok(())
}

#[laravel::test(app = subscriptions_switched_off)]
async fn subscriptions_switched_off_send_nothing_as_recorded(app: Application) -> laravel::Result<()> {
    let tally = replay_group(&app, 3).await?;
    assert_matches(&tally);
    assert_eq!(tally.prompts + tally.posts, 0);

    Ok(())
}
