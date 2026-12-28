//! The MCP tools that work out a figure, against PHP: the calls `fixtures/mcp-read-tools.json`
//! made as random users, made again over the same rows. The text the assistant reads must be the
//! same byte for byte.
//!
//! Spending by category, spending by label and the monthly spending differ from PHP on purpose: PHP
//! added up foreign amounts unconverted, and their expected answers were edited to convert them.

use std::collections::BTreeMap;

use laravel::cache;
use laravel::http::client as http;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::support::{first_difference, replay};

fn as_the_fixture() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("FEATURE_STORE", "database")
        .create()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// The answer with what neither backend orders put in one order: the transactions of a day, a
/// transaction's labels, the categories spent on, the labels tied on what was spent and the budget
/// periods that start on the same day. MySQL returns those as it reads them, so of the last day of a
/// full page each may show other rows, which are left out.
fn settled(text: &str, limit: &Value) -> Value {
    let Ok(mut answer) = serde_json::from_str::<Value>(text) else {
        return text.into();
    };
    let by = |key: &'static str| move |row: &Value| row[key].to_string();
    if let Some(rows) = answer.get_mut("transactions").and_then(Value::as_array_mut) {
        let last_day = rows.last().map(|row| row["date"].clone());
        if limit.as_u64().unwrap_or(50) == rows.len() as u64 {
            rows.retain(|row| Some(&row["date"]) != last_day.as_ref());
        }
        // Stable by day: only the rows of one day change places.
        for day in rows.chunk_by_mut(|one, next| one["date"] == next["date"]) {
            day.sort_by_key(by("id"));
        }
        for row in rows {
            if let Some(labels) = row["labels"].as_array_mut() {
                labels.sort_by_key(by("id"));
            }
        }
    }
    // Ranked by amount: only equal amounts have no order.
    if let Some(labels) = answer.get_mut("labels").and_then(Value::as_array_mut) {
        for tied in labels.chunk_by_mut(|one, next| one["amount"] == next["amount"]) {
            tied.sort_by_key(by("label_id"));
        }
    }
    // Ordered by the day they start.
    if let Some(budgets) = answer
        .pointer_mut("/summary/current/budgets")
        .and_then(Value::as_array_mut)
    {
        for tied in budgets.chunk_by_mut(|one, next| one["start_date"] == next["start_date"]) {
            tied.sort_by_key(by("budget_period_id"));
        }
    }
    if let Some(categories) = answer.get_mut("categories").and_then(Value::as_array_mut) {
        categories.sort_by_key(by("category_id"));
    }

    answer
}

#[laravel::test(app = as_the_fixture)]
async fn the_read_tools_answer_as_recorded(app: Application) -> laravel::Result<()> {
    // No rate is ever fetched: PHP had none but those stored either.
    let _rates = http::fake().with("*", http::response().status(404));
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/mcp-read-tools.json"))?;
    let mut mismatches = Vec::new();
    let mut answered: BTreeMap<&str, usize> = BTreeMap::new();

    for (index, world) in worlds.iter().enumerate() {
        app.travel_to(text(world, "at").parse::<Timestamp>()?);
        cache::flush().await?;
        replay(&world["sql"]).await?;

        for (number, call) in world["calls"].as_array().expect("calls").iter().enumerate() {
            let response = app
                .post("/mcp")
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("Authorization", format!("Bearer {}", text(world, "token")))
                .body(text(call, "body").to_owned())
                .await;
            let answer: Value = serde_json::from_str(&response.text())?;
            let result = &answer["result"];
            let said = result["content"][0]["text"]
                .as_str()
                .or_else(|| answer["error"]["message"].as_str())
                .unwrap_or_default();
            if call["failed"] == false {
                *answered.entry(text(call, "tool")).or_default() += 1;
            }
            let limit = serde_json::from_str::<Value>(text(call, "body"))?["params"]["arguments"]["limit"].clone();
            let (rust, recorded) = (settled(said, &limit), settled(text(call, "text"), &limit));
            // As text: two objects are equal whatever the order of their fields.
            let same = [&rust, &recorded].map(Value::to_string);
            if same[0] == same[1] && result["isError"] == call["failed"] {
                continue;
            }

            let difference =
                first_difference("", &rust, &recorded).unwrap_or_else(|| "the same fields in another order".to_owned());
            mismatches.push(format!(
                "#{index}.{number} {}: {}",
                text(call, "body"),
                difference.chars().take(600).collect::<String>()
            ));
        }
    }

    assert!(
        answered.len() == 11 && answered.values().all(|times| *times >= 8),
        "too few answers to compare: {answered:?}"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
