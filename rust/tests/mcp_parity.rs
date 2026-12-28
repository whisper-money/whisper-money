//! The MCP server against PHP: random messages of both protocol generations, whole and spoiled,
//! sent as `fixtures/mcp.json` sent them to laravel/mcp, with the rows PHP had. The answers
//! must be the same byte for byte, but for the order of the fields of a tool's schema.

use app::models::McpToolCall;
use base64::Engine as _;
use laravel::http::Method;
use laravel::http::client as http;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{first_difference, replay, root_without_a_build};

const FIXTURE: &str = include_str!("fixtures/mcp.json");

fn as_the_fixture() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://app.whisper.test")
        .with_env("APP_BASE_PATH", root_without_a_build().to_string_lossy())
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .with_env("FEATURE_STORE", "database")
        .create()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// Tells apart what the raw bytes can't: the order of a schema's fields.
fn comparable(call: &Value, answer: &Value) -> Value {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(text(call, "raw"))
        .expect("the body");
    let mut answer = answer.clone();
    if answer["status"] == 302 {
        // Each backend draws its own page for the browsers that don't follow a redirect.
        answer["body"] = Value::Null;
        answer["type"] = Value::Null;
    }
    // Blade leaves blank lines and an indentation of its own in the widget preview.
    if let Some(body) = answer["body"].as_str().filter(|body| body.contains("<!DOCTYPE html>")) {
        answer["body"] = body
            .split("\\n")
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
    }
    // Laravel indents the JSON of its own errors.
    if String::from_utf8_lossy(&raw).contains("tools\\/list")
        || [401, 403].iter().any(|status| answer["status"] == *status)
    {
        answer["body"] = serde_json::from_str(text(&answer, "body")).unwrap_or(Value::Null);
    }

    answer
}

async fn send(app: &Application, call: &Value) -> Value {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(text(call, "raw"))
        .expect("the body");
    let method: Method = text(call, "method").parse().expect("a method");
    let mut request = app
        .request(method, format!("https://app.whisper.test{}", text(call, "path")))
        .header("Content-Type", "application/json")
        .body(raw);
    for (name, value) in call["headers"].as_object().expect("headers") {
        request = request.header(name, value.as_str().expect("a header"));
    }
    let response = request.await;

    json!({
        "status": response.status().as_u16(),
        "type": response.header("content-type"),
        "allow": response.header("allow"),
        "buffering": response.header("x-accel-buffering"),
        "challenge": response.header("www-authenticate"),
        "body": response.text(),
    })
}

#[laravel::test(app = as_the_fixture)]
async fn the_server_answers_each_message_as_laravel_mcp_does(app: Application) -> laravel::Result<()> {
    // The forecast converts between currencies, and PHP had no rate.
    let _rates = http::fake().with("*", http::response().status(404));
    let worlds: Vec<Value> = serde_json::from_str(FIXTURE).expect("the fixture");
    let mut mismatches = Vec::new();
    let mut compared = 0;
    let mut answered = 0;

    for (index, world) in worlds.iter().enumerate() {
        let at: Timestamp = text(world, "at").parse().expect("a time");
        app.travel_to(at);
        replay(&world["inserts"]).await?;
        let user: Uuid = text(world, "user").parse().expect("an id");

        for (number, call) in world["calls"].as_array().expect("calls").iter().enumerate() {
            let before = McpToolCall::query()
                .filter(McpToolCall::user_id.eq(user))
                .count()
                .await?;
            let mut rust = comparable(call, &send(&app, call).await);
            let after = McpToolCall::query()
                .filter(McpToolCall::user_id.eq(user))
                .count()
                .await?;
            rust["recorded"] = json!(after - before);
            let mut recorded = comparable(call, &call["answer"]);
            recorded["recorded"] = call["recorded"].clone();
            compared += 1;
            answered += call["recorded"].as_u64().unwrap_or_default();

            if let Some(difference) = first_difference("answer", &rust, &recorded) {
                mismatches.push(format!(
                    "#{index}.{number} {} {}: {}",
                    text(call, "raw"),
                    call["headers"],
                    difference.chars().take(700).collect::<String>()
                ));
            }
        }
    }

    std::fs::remove_dir_all(&laravel::config().app.base_path)?;

    assert!(
        compared > 1_000 && answered > 150,
        "only {compared} messages, {answered} answered by a tool"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches in {compared} messages:\n{}",
        mismatches.len(),
        mismatches.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
