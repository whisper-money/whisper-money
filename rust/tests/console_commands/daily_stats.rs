//! `stats:daily-report` against PHP's, replaying `fixtures/daily-stats.json`: at the same
//! moment, with the same signups and Stripe giving the same answers, it must ask Stripe the same,
//! print the same lines and post the same report to the faked Discord.

// The replay sets config through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use app::models::User;
use laravel::db;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::provider_replay::compared;
use crate::support::stripe_replay::{seen, stripe_answering_after};

const FIXTURE: &str = include_str!("../fixtures/daily-stats.json");
const DISCORD: &str = "https://discord.test/";

#[cfg(feature = "test-hooks")]
fn app_with_stripe() -> Application {
    let builder = app::testing::configure()
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com");

    app::test_hooks::register(builder, std::sync::Arc::default()).create()
}

/// A `Y-m-d H:i:s` moment in UTC, as PHP's `toDateTimeString()` wrote it.
fn moment(value: &Value) -> Timestamp {
    let text = value.as_str().expect("a moment");

    format!("{}Z", text.replace(' ', "T")).parse().expect("a moment")
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_stripe)]
async fn the_daily_report_matches_the_recording_over_random_days(app: Application) -> laravel::Result<()> {
    let cases: Vec<Value> = serde_json::from_str(FIXTURE)?;
    let state = laravel::resolve::<app::test_hooks::TestState>().await?;
    let mut mismatches = Vec::new();

    for (index, case) in cases.iter().enumerate() {
        db::default_connection()?
            .query("delete from users")
            .unprepared()
            .await?;
        let now = moment(&case["now"]);
        app.travel_to(now);
        for signup in case["signups"].as_array().expect("signups") {
            create!(User::factory() {
                created_at: moment(&signup["at"]),
                deleted_at: (signup["deleted"] == true).then_some(now),
            })
            .await?;
        }
        state.set_config(serde_json::from_value(json!({
            "subscriptions.enabled": case["enabled"],
            "services.discord.webhook_url": case["webhook"],
        }))?);
        let discord_status = u16::try_from(case["discord_status"].as_u64().expect("a status"))?;
        let fake = stripe_answering_after(
            http::fake().with("discord.test/*", http::response().status(discord_status)),
            &case["stripe"],
        );

        let result = app
            .command(if case["no_discord"] == true {
                "stats:daily-report --no-discord"
            } else {
                "stats:daily-report"
            })
            .await;

        let (posted, asked): (Vec<_>, Vec<_>) = fake
            .sent()
            .into_iter()
            .partition(|request| request.url().starts_with(DISCORD));
        let recorded_requests: Vec<Value> = case["stripe"]
            .as_array()
            .expect("requests")
            .iter()
            .cloned()
            .map(|mut request| {
                request.as_object_mut().expect("a request").remove("answer");
                request
            })
            .collect();
        compared(
            &format!("{index} at {}", case["now"]),
            &json!({
                "exit": result.exit_code(),
                "output": result.output(),
                "stripe": asked.iter().map(seen).collect::<Vec<_>>(),
                "sent": posted
                    .iter()
                    .map(|request| json!({ "url": request.url(), "body": request.data() }))
                    .collect::<Vec<_>>(),
            }),
            &json!({
                "exit": case["exit"],
                "output": case["output"],
                "stripe": recorded_requests,
                "sent": case["sent"],
            }),
            &mut mismatches,
        );
    }

    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));

    Ok(())
}
