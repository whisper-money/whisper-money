//! `/api/cashflow/*` and `/api/dashboard/*`: the requests `fixtures/analytics-routes.json` sent as
//! random users, sent again over the same rows. Every status, redirect, error and figure must be
//! the same, but for the text of a refusal that is no validation error (403, 404, 500), which is
//! compared by its status.
//!
//! The recording added up foreign amounts unconverted in the spending by category and the monthly
//! spending. Their expected answers were edited to convert them, as the app does.

use std::collections::BTreeMap;

use app::models::User;
use laravel::cache;
use laravel::http::client;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{first_difference, replay};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// The route a request is for, without the account's id or the query.
fn route(uri: &str) -> String {
    let path = uri.split('?').next().unwrap_or(uri);

    path.split('/')
        .filter(|segment| segment.len() != 36)
        .collect::<Vec<_>>()
        .join("/")
}

/// An answer without the text of a refusal that is no validation error, worded apart all over the app.
fn settled(mut answer: Value) -> Value {
    let status = answer["status"].as_u64().unwrap_or_default();
    if status >= 400 && status != 422 {
        answer["body"] = Value::Null;
    }

    answer
}

#[laravel::test]
async fn the_analytics_routes_answer_as_recorded(app: Application) -> laravel::Result<()> {
    // No rate is ever fetched: the recording had none but those stored either.
    let _rates = client::fake().with("*", client::response().status(404));
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/analytics-routes.json"))?;
    let mut mismatches = Vec::new();
    let mut answered: BTreeMap<String, usize> = BTreeMap::new();

    for (index, world) in worlds.iter().enumerate() {
        app.travel_to(text(world, "at").parse::<Timestamp>()?);
        cache::flush().await?;
        replay(&world["sql"]).await?;
        let user = User::find(text(world, "user").parse::<Uuid>()?)
            .await?
            .expect("the user");

        for (number, call) in world["calls"].as_array().expect("calls").iter().enumerate() {
            let uri = text(call, "uri");
            let response = app
                .get(uri)
                .acting_as(&user)
                .header(
                    "accept",
                    if call["json"] == true {
                        "application/json"
                    } else {
                        "text/html"
                    },
                )
                .header("referer", "http://localhost/cashflow")
                .await;
            let is_json = response
                .header("content-type")
                .is_some_and(|kind| kind.contains("json"));
            let errors = response
                .session("errors.default")
                .filter(|errors| errors.as_object().is_some_and(|errors| !errors.is_empty()))
                .cloned();
            let rust = json!({
                "status": response.status().as_u16(),
                "never_cached": response.header("cache-control").is_some_and(|cache| cache.contains("no-store")),
                "location": response.header("location"),
                "errors": errors,
                "body": if is_json { response.json() } else { Value::Null },
            });
            let recorded = json!({
                "status": call["status"],
                "never_cached": text(call, "cache").contains("no-store"),
                "location": call["location"], "errors": call["errors"], "body": call["body"],
            });
            let (rust, recorded) = (settled(rust), settled(recorded));
            if call["status"] == 200 {
                *answered.entry(route(uri)).or_default() += 1;
            }
            // As text: two objects are equal whatever the order of their fields.
            let same = [&rust, &recorded].map(Value::to_string);
            if same[0] == same[1] {
                continue;
            }

            let difference =
                first_difference("", &rust, &recorded).unwrap_or_else(|| "the same fields in another order".to_owned());
            mismatches.push(format!(
                "#{index}.{number} {uri}: {}",
                difference.chars().take(400).collect::<String>()
            ));
        }
    }

    assert!(
        answered.len() == 12 && answered.values().all(|times| *times >= 12),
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
