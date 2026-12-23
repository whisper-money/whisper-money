//! The MCP tools that write (all but the dashboard and widget ones), against PHP: the calls `fixtures/mcp-write-tools-by-php.php` made as random users, made again over the same
//! rows. Each must say the same and leave the same rows, with an id the call made up as `new`.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use laravel::cache;
use laravel::db::{self, Row};
use laravel::http::client as http;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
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

/// The ids PHP had when the calls began: any other was made up by a write.
struct KnownIds {
    uuid: Regex,
    ids: HashSet<String>,
}

impl KnownIds {
    fn of(world: &Value) -> Self {
        let uuid = Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").expect("a pattern");
        let ids = world["sql"]
            .as_array()
            .expect("inserts")
            .iter()
            .filter_map(Value::as_str)
            .flat_map(|sql| uuid.find_iter(sql).map(|id| id.as_str().to_owned()))
            .collect();

        Self { uuid, ids }
    }

    fn settle(&self, text: &str) -> String {
        self.uuid
            .replace_all(text, |id: &regex::Captures<'_>| {
                if self.ids.contains(&id[0]) {
                    id[0].to_owned()
                } else {
                    "new".to_owned()
                }
            })
            .into_owned()
    }
}

fn rows<'a>(call: &'a Value, key: &str) -> BTreeSet<&'a str> {
    let rows = call[key].as_array().expect("rows");

    rows.iter().filter_map(Value::as_str).collect()
}

/// The rows a write may touch, each as its table and its JSON.
async fn state(world: &Value, known: &KnownIds) -> laravel::Result<Vec<String>> {
    let rows: Vec<Row> = db::default_connection()?
        .query(db::AssertSqlSafe(text(world, "state").to_owned()))
        .select()
        .await?;

    rows.iter()
        .map(|row| {
            let (table, json): (String, String) = (row.try_get("table")?, row.try_get("row")?);

            Ok(format!("{table} {}", known.settle(&json)))
        })
        .collect()
}

/// The answer, with a transaction's labels, which neither backend orders, in one order.
fn settled(text: &str) -> Value {
    let Ok(mut answer) = serde_json::from_str::<Value>(text) else {
        return text.into();
    };
    let sort = |transaction: &mut Value| {
        if let Some(labels) = transaction["labels"].as_array_mut() {
            labels.sort_by_key(|label| label["id"].to_string());
        }
    };
    if let Some(transaction) = answer.get_mut("transaction") {
        sort(transaction);
    }
    answer
        .get_mut("parts")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .for_each(sort);

    answer
}

/// PHP names no category for one an automation rule set as the transaction was created: it had
/// already loaded the empty relation. Rust names it.
fn forget_ruled_category(rust: &mut Value, php: &Value) {
    let shown = &php["transaction"];
    if shown["category"].is_null() && !shown["category_id"].is_null() {
        rust["transaction"]["category"] = Value::Null;
    }
}

#[laravel::test(app = as_the_fixture)]
async fn the_write_tools_answer_and_write_as_php_does(app: Application) -> laravel::Result<()> {
    let _mail = laravel::mail::fake();
    let _http = http::fake().with("*", http::response().status(404));
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/mcp-write-tools-by-php.json"))?;
    let mut mismatches = Vec::new();
    let mut done: BTreeMap<&str, usize> = BTreeMap::new();

    for (index, world) in worlds.iter().enumerate() {
        let known = KnownIds::of(world);
        cache::flush().await?;
        replay(&world["sql"]).await?;

        let mut before = state(world, &known).await?;
        for (number, call) in world["calls"].as_array().expect("calls").iter().enumerate() {
            // PHP starts each call with an empty cache, which the matches of a rule are kept in.
            cache::flush().await?;
            app.travel_to(text(call, "at").parse::<Timestamp>()?);
            let response = app
                .post("/mcp")
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("Authorization", format!("Bearer {}", text(call, "token")))
                .body(text(call, "body").to_owned())
                .await;
            let answer: Value = serde_json::from_str(&response.text())?;
            let result = &answer["result"];
            let said = result["content"][0]["text"]
                .as_str()
                .or_else(|| answer["error"]["message"].as_str())
                .unwrap_or_default();
            if call["failed"] == false {
                *done.entry(text(call, "tool")).or_default() += 1;
            }

            let after = state(world, &known).await?;
            let was: HashSet<&String> = before.iter().collect();
            let wrote: BTreeSet<&str> = after
                .iter()
                .filter(|row| !was.contains(row))
                .map(String::as_str)
                .collect();
            let is: HashSet<&String> = after.iter().collect();
            let dropped: BTreeSet<&str> = before
                .iter()
                .filter(|row| !is.contains(row))
                .map(String::as_str)
                .collect();
            let (php_wrote, php_dropped) = (rows(call, "wrote"), rows(call, "dropped"));

            let (mut rust, php) = (settled(&known.settle(said)), settled(text(call, "text")));
            forget_ruled_category(&mut rust, &php);
            let mut differences = Vec::new();
            let (rust_text, php_text) = (rust.to_string(), php.to_string());
            if rust_text != php_text || result["isError"] != call["failed"] {
                differences.push(first_difference("", &rust, &php).unwrap_or_else(|| "in another order".to_owned()));
            }
            differences.extend(wrote.difference(&php_wrote).map(|row| format!("only rust wrote {row}")));
            differences.extend(php_wrote.difference(&wrote).map(|row| format!("only php wrote {row}")));
            differences.extend(
                dropped
                    .symmetric_difference(&php_dropped)
                    .map(|row| format!("only one dropped {row}")),
            );
            if after.len() as u64 != call["rows"].as_u64().unwrap_or_default() {
                differences.push(format!("rust left {} rows, php {}", after.len(), call["rows"]));
            }
            if !differences.is_empty() {
                mismatches.push(format!(
                    "#{index}.{number} {}\n    {}",
                    text(call, "body"),
                    differences.join("\n    ").chars().take(2500).collect::<String>()
                ));
            }
            before = after;
        }
    }

    assert!(
        done.len() == 25 && done.values().all(|times| *times >= 8),
        "too few writes to compare: {done:?}"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(30).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
