//! What the open-banking cross-checks share: the provider's canned replies as the fake gives them,
//! the page a response renders, the rows a query aggregates as JSON, and comparing a step.

use laravel::db;
use laravel::http::client as http;
use serde_json::{Value, json};

/// A canned reply of a fixture as the fake gives it: a timeout, a raw body or JSON with its headers.
pub fn reply(answer: &Value) -> http::FakeHandler {
    match answer["kind"].as_str() {
        Some("timeout") => http::failed_connection(),
        Some("raw") => http::response()
            .status(status_of(answer))
            .body(answer["body"].as_str().unwrap_or_default().to_owned())
            .into(),
        _ => {
            let mut response = http::response().status(status_of(answer)).json(answer["json"].clone());
            for (name, value) in answer["headers"].as_object().into_iter().flatten() {
                response = response.header(name, value.as_str().unwrap_or_default());
            }
            response.into()
        }
    }
}

fn status_of(answer: &Value) -> u16 {
    u16::try_from(answer["status"].as_u64().unwrap_or(200)).expect("a status")
}

/// A fake answering with `answers` in order, and a 404 past them.
pub fn fake_replying(answers: &Value) -> http::HttpFake {
    replying(http::fake(), answers)
}

/// `fake` answering what its own patterns leave with `answers` in order, and a 404 past them.
pub fn replying(fake: http::HttpFake, answers: &Value) -> http::HttpFake {
    let mut replies = http::sequence();
    for answer in answers.as_array().expect("answers") {
        replies = replies.push(reply(answer));
    }

    fake.with("*", replies.when_empty(http::response().status(404).json(json!([]))))
}

/// The Inertia page an HTML response renders.
pub fn page_of(html: &str) -> Option<Value> {
    let start = html.find(r#"type="application/json">"#)? + r#"type="application/json">"#.len();
    let end = start + html[start..].find("</script>")?;

    serde_json::from_str(&html[start..end]).ok()
}

/// The rows a `CAST(JSON_ARRAYAGG(…) AS CHAR)` query aggregates.
///
/// # Errors
///
/// Fails when the query fails or doesn't answer JSON.
pub async fn rows(sql: String) -> laravel::Result<Vec<Value>> {
    let text: Option<String> = db::default_connection()?.query(db::AssertSqlSafe(sql)).scalar().await?;

    Ok(text
        .map(|text| serde_json::from_str(&text))
        .transpose()?
        .unwrap_or_else(|| json!([]))
        .as_array()
        .cloned()
        .unwrap_or_default())
}

/// The difference every route that binds a model has, not a port's: Laravel for Rust answers a
/// missing model with `Not Found` where PHP names it.
pub fn missing_model_message(rust: &Value, php: &Value) -> bool {
    php["status"] == 404
        && rust["status"] == 404
        && php["json"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("No query results for model"))
        && rust["json"]["message"] == "Not Found"
}

/// The same for a route that doesn't match (an empty parameter): PHP names the route.
pub fn unmatched_route_message(rust: &Value, php: &Value) -> bool {
    php["status"] == 404
        && rust["status"] == 404
        && php["json"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("The route ") && message.ends_with(" could not be found."))
        && rust["json"]["message"] == "Not Found"
}

/// Records where `rust` parts from `php`, if it does.
pub fn compared(label: &str, rust: &Value, php: &Value, mismatches: &mut Vec<String>) {
    if let Some(difference) = super::first_difference(label, rust, php) {
        mismatches.push(difference);
    }
}
