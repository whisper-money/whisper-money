//! The commands that set up and read Stripe, `email:test` and `stats:subscription-funnel` against PHP's:
//! what `fixtures/stripe-commands.json` ran them over, run again here from the same rows with
//! Stripe and the AI giving the same answers, comparing every request, exit code, line of output,
//! email and row left behind.

// The replay sets config through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use std::time::Duration;

use app::mail::banking::BankingConnectionActionRequiredEmail;
use app::mail::drip::{
    AnnualRenewalEmail, BankReconnectEmail, FeedbackEmail, ImportHelpEmail, InactiveBankedEmail, InactiveNoBankEmail,
    OnboardingReminderEmail, PaymentActionRequiredEmail, PaymentFailedEmail, PromoCodeEmail, WelcomeEmail,
};
use app::models::concerns::SoftDeletes;
use app::models::{FailedInvoice, User};
use app::support::cache_store::SerializedValues;
use laravel::cache;
use laravel::http::client::{self as http, FakeHandler, Request};
use laravel::mail::{self, MailFake};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use regex::Regex;
use serde_json::{Value, json};

use crate::support::drip_replay::{recorded_mail, restore, sent_mails_of, sorted};
use crate::support::provider_replay::compared;
use crate::support::stripe_replay::{seen, stripe_answering_after};

const FIXTURE: &str = include_str!("fixtures/stripe-commands.json");

const TABLES: [&str; 12] = [
    "users",
    "user_settings",
    "subscriptions",
    "spaces",
    "space_user",
    "banks",
    "accounts",
    "categories",
    "transactions",
    "failed_invoices",
    "banking_connections",
    "cache",
];

const PRICES: &str = "stripe_lookup_keys_by_price_id";
const BASELINE: &str = "report_summary_baseline:subscription-funnel";

#[cfg(feature = "test-hooks")]
fn app_with_stripe() -> Application {
    let builder = app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_REPORTS_PROVIDER", "gemini")
        .with_env("AI_REPORTS_MODEL", "gemini-flash-latest")
        .with_env("AI_REPORTS_TIMEOUT", "30");

    app::test_hooks::register(builder, std::sync::Arc::default()).create()
}

/// Stripe, the AI and Discord, each giving the answers PHP got.
fn providers(step: &Value) -> http::HttpFake {
    let answer = step["answer"].clone();
    let fake = http::fake().with("discord.test/*", http::response().status(204)).with(
        "gemini.test/*",
        move |_: &Request| -> FakeHandler {
            match answer.as_u64() {
                Some(status) => http::response()
                    .status(u16::try_from(status).expect("a status"))
                    .json(json!({ "error": { "message": "refused" } }))
                    .into(),
                None => http::response()
                    .json(json!({
                        "id": "interaction",
                        "status": "completed",
                        "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": answer }] }],
                    }))
                    .into(),
            }
        },
    );

    stripe_answering_after(fake, &step["stripe"])
}

fn command_line(step: &Value) -> String {
    let mut line = step["command"].as_str().expect("a command").to_owned();
    for (name, value) in step["options"].as_object().into_iter().flatten() {
        line.push_str(&match value {
            Value::String(argument) => format!(" '{argument}'"),
            Value::Bool(_) => format!(" {name}"),
            value => format!(" {name}={value}"),
        });
    }

    line
}

/// A request to the AI, compared byte for byte, or to Discord, as JSON.
fn posted(url: &str, body: &str) -> Value {
    if url.contains("discord.test") {
        json!([url, serde_json::from_str::<Value>(body).unwrap_or_default()])
    } else {
        json!([url, body])
    }
}

fn mails(fake: &MailFake) -> Vec<Value> {
    let mut mails = Vec::new();
    sent_mails_of::<WelcomeEmail>(fake, &mut mails);
    sent_mails_of::<FeedbackEmail>(fake, &mut mails);
    sent_mails_of::<ImportHelpEmail>(fake, &mut mails);
    sent_mails_of::<OnboardingReminderEmail>(fake, &mut mails);
    sent_mails_of::<PromoCodeEmail>(fake, &mut mails);
    sent_mails_of::<InactiveNoBankEmail>(fake, &mut mails);
    sent_mails_of::<InactiveBankedEmail>(fake, &mut mails);
    sent_mails_of::<AnnualRenewalEmail>(fake, &mut mails);
    sent_mails_of::<PaymentFailedEmail>(fake, &mut mails);
    sent_mails_of::<PaymentActionRequiredEmail>(fake, &mut mails);
    sent_mails_of::<BankingConnectionActionRequiredEmail>(fake, &mut mails);
    sent_mails_of::<BankReconnectEmail>(fake, &mut mails);

    mails
}

/// The account the step made, as the generator records it.
async fn made(step: &Value) -> laravel::Result<Vec<Value>> {
    let known = step["sql"].to_string();
    let mut made = Vec::new();
    for user in User::query().filter(User::not_deleted()).get().await? {
        if known.contains(&user.id.to_string()) {
            continue;
        }
        made.push(json!({
            "name": user.name,
            "email": user.email,
            "locale": user.locale,
            "format_locale": user.format_locale,
            "currency_code": user.currency_code,
            "timezone": user.timezone,
            "email_verified_at": user.email_verified_at.map(|_| "set"),
            "onboarded_at": user.onboarded_at.map(|_| "set"),
            "price_arm": user.price_arm,
            "spaces": i32::from(user.personal_space().first().await?.is_some()),
            "id": user.id.to_string(),
        }));
    }

    Ok(made)
}

/// The step with the ids of the account it made and of `email:test`'s sample connection, which each
/// side draws, written the same.
fn with_one_id(mut step: Value) -> Value {
    let connection = Regex::new("/connections/[0-9a-f-]{36}/").expect("a pattern");
    step = serde_json::from_str(&connection.replace_all(&step.to_string(), "/connections/ID/")).expect("the same step");
    let ids: Vec<String> = step["made"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|user| user["id"].as_str().map(str::to_owned))
        .collect();
    for id in ids {
        step = serde_json::from_str(&step.to_string().replace(&id, "ID")).expect("the same step");
    }

    step
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_stripe)]
async fn the_stripe_commands_email_test_and_the_funnel_match_the_recording(app: Application) -> laravel::Result<()> {
    let steps: Vec<Value> = serde_json::from_str(FIXTURE)?;
    let state = laravel::resolve::<app::test_hooks::TestState>().await?;
    let mut mismatches = Vec::new();
    let (mut requests, mut mailed) = (0, 0);

    for (index, step) in steps.iter().enumerate() {
        restore(&TABLES, &step["sql"]).await?;
        app.travel_to(step["now"].as_str().expect("a time").parse::<Timestamp>()?);
        state.set_config(serde_json::from_value(step["config"].clone())?);
        let prices = SerializedValues::database()?;
        let old = [("price_old".to_owned(), "whisper_pro_monthly".to_owned())];
        prices.put_string_map(PRICES, &old, Duration::from_secs(3600)).await?;
        cache::forget(BASELINE).await?;
        if !step["baseline"].is_null() {
            cache::put(BASELINE, step["baseline"].clone(), 24.hours()).await?;
        }
        let providers = providers(step);
        let outbox = mail::fake();

        let result = app.command(&command_line(step)).await;

        let (stripe, others): (Vec<_>, Vec<_>) = providers
            .sent()
            .into_iter()
            .partition(|request| request.url().starts_with("https://api.stripe.com/"));
        let mails = mails(&outbox);
        requests += stripe.len();
        mailed += mails.len();
        let rust = with_one_id(json!({
            "exit": result.exit_code(),
            "output": result.output(),
            "stripe": stripe.iter().map(seen).collect::<Vec<_>>(),
            "http": others
                .iter()
                .map(|request| posted(request.url(), &String::from_utf8_lossy(request.body())))
                .collect::<Vec<_>>(),
            "mails": sorted(mails),
            "made": made(step).await?,
            "invoices_left": FailedInvoice::query().count().await?,
            "prices_cached": prices.string_map(PRICES).await?.is_some(),
            "baseline_after": cache::get::<Value>(BASELINE).await?,
        }));

        let asked: Vec<Value> = step["stripe"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
            .map(|mut request| {
                request.as_object_mut().expect("a request").remove("answer");
                request
            })
            .collect();
        let recorded = with_one_id(json!({
            "exit": step["exit"],
            "output": step["output"],
            "stripe": asked,
            "http": step["http"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|request| {
                    posted(
                        request["url"].as_str().unwrap_or_default(),
                        request["body"].as_str().unwrap_or_default(),
                    )
                })
                .collect::<Vec<_>>(),
            "mails": sorted(step["mails"].as_array().into_iter().flatten().cloned().map(recorded_mail).collect()),
            "made": step["made"],
            "invoices_left": step["invoices_left"],
            "prices_cached": step["prices_cached"],
            "baseline_after": step["baseline_after"],
        }));
        let label = format!("{index} {}", command_line(step));
        compared(&label, &rust, &recorded, &mut mismatches);
    }

    println!(
        "{} steps, {requests} requests to Stripe, {mailed} emails, {} mismatches",
        steps.len(),
        mismatches.len()
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert!(requests > 500 && mailed > 60, "{requests} requests, {mailed} emails");

    Ok(())
}
