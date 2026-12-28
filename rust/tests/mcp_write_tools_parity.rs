//! The MCP tools that write, and the dashboard and widget ones: the calls
//! `fixtures/mcp-write-tools.json` and `fixtures/mcp-dashboard-tools.json` made as random users,
//! made again over the same rows. Each must say the same and leave the same rows, with an id the
//! call made up as `new`.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use laravel::cache;
use laravel::db::{self, Row};
use laravel::http::client as http;
use laravel::process::{self, FakeResult, Invocation};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
use serde_json::Value;

use crate::support::{bun, first_difference, replay, root_without_a_build};

fn as_the_fixture() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("FEATURE_STORE", "database")
        .create()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// The ids there were when the calls began: any other was made up by a write.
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

/// The answer, with a transaction's labels, which nothing orders, in one order.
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
    for list in ["parts", "sample"] {
        answer
            .get_mut(list)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .for_each(sort);
    }

    answer
}

/// The recording names no category for one an automation rule set as the transaction was created.
/// The app names it.
fn forget_ruled_category(rust: &mut Value, recorded: &Value) {
    let shown = &recorded["transaction"];
    if shown["category"].is_null() && !shown["category_id"].is_null() {
        rust["transaction"]["category"] = Value::Null;
    }
}

/// The app's root with a preview build of its own, the one `mcp-dashboard-tools.json` was recorded
/// with, and that fixture's browser.
fn with_a_preview_build() -> Application {
    let base = root_without_a_build();
    let build = base.join("public/build/widget-preview");
    std::fs::create_dir_all(&build).expect("a folder");
    std::fs::write(build.join("widget-preview.js"), "const end = \"</script>\";").expect("a script");
    std::fs::write(build.join("widget-preview.css"), ".wm-widget{}").expect("a stylesheet");

    app::testing::configure()
        .with_env("APP_URL", "http://localhost")
        .with_env("APP_BASE_PATH", base.to_string_lossy())
        .with_env(
            "MONTHLY_SUMMARY_NODE_BINARY",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-widget-browser.mjs"),
        )
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("FEATURE_STORE", "database")
        .create()
}

/// The fixture's browser run for real, with Node: the compiler is a fake, so every process is.
fn browser(invocation: &Invocation) -> FakeResult {
    let output = std::process::Command::new(invocation.program())
        .args(invocation.arguments())
        .output()
        .expect("node");

    process::result()
        .output(output.stdout)
        .error_output(output.stderr)
        .exit_code(output.status.code().unwrap_or(1))
}

/// Makes the calls of `worlds` again. How many times each tool did its work, once every call said
/// and wrote what was recorded.
async fn replay_calls<'a>(app: &Application, worlds: &'a [Value]) -> laravel::Result<BTreeMap<&'a str, usize>> {
    let _mail = laravel::mail::fake();
    let _http = http::fake().with("*", http::response().status(404));
    let mut mismatches = Vec::new();
    let mut done: BTreeMap<&str, usize> = BTreeMap::new();

    for (index, world) in worlds.iter().enumerate() {
        let known = KnownIds::of(world);
        cache::flush().await?;
        replay(&world["sql"]).await?;

        let mut before = state(world, &known).await?;
        for (number, call) in world["calls"].as_array().expect("calls").iter().enumerate() {
            // Each call was recorded with an empty cache, which the matches of a rule are kept in.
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
            let (recorded_wrote, recorded_dropped) = (rows(call, "wrote"), rows(call, "dropped"));

            let (mut rust, recorded) = (settled(&known.settle(said)), settled(text(call, "text")));
            forget_ruled_category(&mut rust, &recorded);
            let mut differences = Vec::new();
            let (rust_text, recorded_text) = (rust.to_string(), recorded.to_string());
            // The recording has a saved manifest in the order it was sent; the app answers it in
            // the stored one.
            let is_same = if call.get("meta").is_some() {
                rust == recorded
            } else {
                rust_text == recorded_text
            };
            if !is_same || result["isError"] != call["failed"] {
                differences.push(first_difference("", &rust, &recorded).unwrap_or_else(|| {
                    format!("in another order\n    actual   {rust_text}\n    recorded {recorded_text}")
                }));
            }
            if let Some(meta) = call.get("meta") {
                let rust: Value = serde_json::from_str(&known.settle(&result["_meta"].to_string()))?;
                let recorded: Value = serde_json::from_str(meta.as_str().unwrap_or_default())?;
                differences.extend(first_difference("_meta", &rust, &recorded));
            }
            differences.extend(
                wrote
                    .difference(&recorded_wrote)
                    .map(|row| format!("only the app wrote {row}")),
            );
            differences.extend(
                recorded_wrote
                    .difference(&wrote)
                    .map(|row| format!("only the recording wrote {row}")),
            );
            differences.extend(
                dropped
                    .symmetric_difference(&recorded_dropped)
                    .map(|row| format!("only one dropped {row}")),
            );
            if after.len() as u64 != call["rows"].as_u64().unwrap_or_default() {
                differences.push(format!(
                    "the app left {} rows, the recording {}",
                    after.len(),
                    call["rows"]
                ));
            }
            if !differences.is_empty() {
                mismatches.push(format!(
                    "#{index}.{number} {}\n    {}",
                    text(call, "body"),
                    differences.join("\n    ").chars().take(12000).collect::<String>()
                ));
            }
            before = after;
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(400).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(done)
}

#[laravel::test(app = as_the_fixture)]
async fn the_write_tools_answer_and_write_as_recorded(app: Application) -> laravel::Result<()> {
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/mcp-write-tools.json"))?;
    let done = replay_calls(&app, &worlds).await?;

    assert!(
        done.len() == 25 && done.values().all(|times| *times >= 8),
        "too few writes to compare: {done:?}"
    );

    Ok(())
}

#[laravel::test(app = with_a_preview_build)]
async fn the_dashboard_and_widget_tools_answer_and_write_as_recorded(app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/mcp-dashboard-tools.json"))?;
    let bun = bun(&fixture["compiled"]);
    let _processes = process::fake().with("*", move |invocation: &Invocation| {
        if invocation.input().is_some() {
            bun(invocation)
        } else {
            browser(invocation)
        }
    });
    let done = replay_calls(&app, fixture["worlds"].as_array().expect("the worlds")).await;
    std::fs::remove_dir_all(&laravel::config().app.base_path)?;
    let done = done?;

    assert!(
        done.len() == 10
            && done
                .iter()
                .all(|(tool, times)| *times >= 4 || *tool == "get_widget_sdk"),
        "too few calls to compare: {done:?}"
    );

    Ok(())
}
