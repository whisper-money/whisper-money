//! What the app says when it refuses an input, in English, Spanish and French: the refusals of
//! `fixtures/validation-messages.json`, translated from the same English, and the same bodies sent
//! to the same routes by readers of each language.
//!
//! Some bodies are refused for other reasons in English already: a value of the wrong type fails
//! every rule of its field in the recording, and stops at the first here. There, each message both
//! give is compared; everywhere else, the whole answer.

use std::collections::BTreeMap;

use app::http::validation_errors::translated;
use app::locale::language_line;
use app::models::User;
use laravel::cache;
use laravel::http::client;
use laravel::model::update;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::support::{first_difference, replay};

const LANGUAGES: [&str; 3] = ["en", "es", "fr"];

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/validation-messages.json")).expect("the fixture")
}

fn report(mismatches: &[String]) {
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[laravel::test]
async fn every_rule_refuses_in_the_recorded_language(_app: Application) {
    let fixture = fixture();
    let mut mismatches = Vec::new();

    for said in fixture["messages"].as_array().expect("messages") {
        let english: InvalidInput = serde_json::from_value(said["en"].clone()).expect("messages by field");
        for language in LANGUAGES {
            let rust = json!(translated(&english, language));
            if let Some(difference) = first_difference("", &rust, &said[language]) {
                mismatches.push(format!("{language}{difference}"));
            }
        }
    }
    for (key, said) in fixture["lines"].as_object().expect("lines") {
        for language in LANGUAGES {
            let rust = language_line(language, key);
            if rust != said[language] {
                mismatches.push(format!("{language} {key}: {rust}"));
            }
        }
    }

    report(&mismatches);
}

/// What each field's English messages are in another language's answer to the same body.
fn translations(english: &Value, translated: &Value) -> BTreeMap<(String, String), String> {
    let messages = |answer: &Value| -> Vec<(String, String)> {
        ["/errors", "/body/errors"]
            .into_iter()
            .filter_map(|path| answer.pointer(path)?.as_object().cloned())
            .flatten()
            .flat_map(|(field, messages)| {
                let messages = messages.as_array().cloned().unwrap_or_default();

                messages
                    .into_iter()
                    .map(move |message| (field.clone(), message.as_str().unwrap_or_default().to_owned()))
            })
            .collect()
    };
    let (english, translated) = (messages(english), messages(translated));
    assert_eq!(english.len(), translated.len(), "{english:?} {translated:?}");

    english
        .into_iter()
        .zip(translated)
        .map(|(message, (_, said))| (message, said))
        .collect()
}

/// With the plans on: the API and the MCP server ask for a paid one.
fn with_plans() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test(app = with_plans)]
async fn the_routes_refuse_in_the_recorded_language(app: Application) -> laravel::Result<()> {
    let _nothing = client::fake().with("*", client::response().status(404));
    let fixture = fixture();
    app.travel_to(text(&fixture, "at").parse::<Timestamp>()?);
    replay(&fixture["sql"]).await?;
    let user_id = text(&fixture, "user").parse::<Uuid>()?;
    let mut mismatches = Vec::new();
    let mut same_in_english = 0;

    for (number, call) in fixture["calls"].as_array().expect("calls").iter().enumerate() {
        let (kind, by, uri) = (text(call, "kind"), text(call, "by"), text(call, "uri"));
        let recorded = &call["answers"];
        let mut english = Value::Null;
        for language in LANGUAGES {
            cache::flush().await?;
            let mut user = User::find(user_id).await?.expect("the user");
            update!(user {
                locale: Some(language.to_owned())
            })
            .quietly()
            .await?;

            let uri = if by == "query" {
                format!("{uri}?lang={language}")
            } else {
                uri.to_owned()
            };
            let is_api = kind == "api";
            let mut request = app
                .request(text(call, "method").parse().expect("a method"), &uri)
                // Before the headers: it sets an `accept` of its own.
                .json(&call["body"])
                .header(
                    "accept",
                    if is_api || kind == "json" {
                        "application/json"
                    } else {
                        "text/html"
                    },
                )
                .header("referer", "http://localhost/start")
                .header(
                    "accept-language",
                    if by == "header" || is_api { language } else { "en" },
                );
            if by == "session" {
                request = request.with_session(json!({ "locale": language }));
            }
            if is_api {
                request = request.header(
                    "authorization",
                    format!(
                        "Bearer {}",
                        text(&fixture["tokens"], if uri == "/mcp" { "mcp" } else { "api" })
                    ),
                );
            } else if kind != "guest" {
                request = request.acting_as(&user);
            }

            let response = request.await;
            let is_json = response
                .header("content-type")
                .is_some_and(|content_type| content_type.contains("json"));
            let rust = json!({
                "status": response.status().as_u16(),
                "errors": if is_json { None } else { response.session("errors.default").cloned() },
                "body": if is_json { response.json() } else { Value::Null },
            });
            if language == "en" {
                english = rust.clone();
                same_in_english += usize::from(english == recorded["en"]);
            }
            // Not every message is said by both, so what the recording leaves in English is looked
            // at apart.
            for ((field, message), said) in translations(&recorded["en"], &recorded[language]) {
                let left = translated(&InvalidInput::new().with(&field, &message), language);
                if !is_api && said == message && left.errors()[&field] != [message.as_str()] {
                    mismatches.push(format!(
                        "#{number} {language} {field}: the app translates it as {left:?}, the recording leaves it in English"
                    ));
                }
            }
            let difference = if english == recorded["en"] {
                first_difference("", &rust, &recorded[language])
            } else {
                let expected = translations(&recorded["en"], &recorded[language]);
                translations(&english, &rust)
                    .into_iter()
                    .find(|(message, said)| expected.get(message).is_some_and(|recorded| recorded != said))
                    .map(|(message, said)| format!("{message:?}: actual {said}"))
            };
            if let Some(difference) = difference {
                mismatches.push(format!("#{number} {language} {uri} {}: {difference}", call["body"]));
            }
        }
    }

    assert!(
        same_in_english > 200,
        "too few answers to compare whole: {same_in_english}"
    );
    report(&mismatches);

    Ok(())
}
