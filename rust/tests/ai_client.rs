//! The model client against what laravel/ai sends and reads: every case of
//! `fixtures/ai-prompts-by-php.json`, prompted through a faked Gemini that answers as PHP's fake did.
//! No provider is ever reached.

use app::services::ai::client::{self, AiError, Prompt};
use laravel::http::client as http;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/ai-prompts-by-php.json");

fn app_with_a_fake_gemini() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .create()
}

fn error_kind(error: &AiError) -> &'static str {
    match error {
        AiError::Connection(_) => "connection",
        AiError::RateLimited => "rate_limited",
        AiError::Overloaded(_) => "overloaded",
        AiError::InsufficientCredits => "insufficient_credits",
        AiError::InvalidApiKey(..) => "invalid_api_key",
        AiError::Request(..) => "request",
        AiError::Response(_) => "response",
        AiError::UnsupportedProvider(_) => "unsupported_provider",
    }
}

#[laravel::test(app = app_with_a_fake_gemini)]
async fn prompts_match_the_ones_php_sends(_app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let instructions = fixture["instructions"].as_str().expect("the instructions");
    let cases = fixture["cases"].as_array().expect("the cases");
    let first_body: Value = serde_json::from_str(cases[0]["sent"][0]["body"].as_str().expect("a body"))?;
    let schema = first_body["response_format"]["schema"].clone();
    let mut mismatches = Vec::new();

    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let mut response = http::response()
            .status(u16::try_from(case["response"]["status"].as_u64().expect("a status"))?)
            .body(case["response"]["body"].as_str().expect("a body").to_owned());
        for (header, value) in case["response"]["headers"].as_object().expect("the headers") {
            response = response.header(header, value.as_str().expect("a header value"));
        }
        let fake = http::fake().with("*", response).prevent_stray_requests();

        let answer = client::send(&Prompt {
            instructions,
            schema: Some(&schema),
            text: case["text"].as_str().expect("a text"),
            provider: "gemini",
            model: "gemini-flash-latest",
            timeout_seconds: client::DEFAULT_TIMEOUT_SECONDS,
        })
        .await;

        let sent: Vec<Value> = fake
            .sent()
            .iter()
            .map(|request| {
                json!({
                    "url": request.url(),
                    "key": request.header("x-goog-api-key"),
                    "body": String::from_utf8_lossy(request.body()),
                })
            })
            .collect();
        if Value::Array(sent) != case["sent"] {
            mismatches.push(format!("{name}: the requests differ"));
        }
        let outcome = match answer {
            Ok(answer) => json!({ "structured": answer.structured, "answer": answer.text }),
            Err(error) => json!({
                "error": error.downcast_ref::<AiError>().map(error_kind),
                "message": error.to_string(),
            }),
        };
        let expected = match case.get("error") {
            Some(error) => json!({ "error": error, "message": case["message"] }),
            None => json!({ "structured": case["structured"], "answer": case["answer"] }),
        };
        if outcome != expected {
            mismatches.push(format!("{name}: {outcome} where PHP has {expected}"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} mismatch(es):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

#[laravel::test(app = app_with_a_fake_gemini)]
async fn an_unreachable_provider_is_a_transient_failure(_app: Application) {
    let _fake = http::fake().with("*", http::failed_connection());

    let error = client::send(&Prompt {
        instructions: "Answer.",
        schema: None,
        text: "Hi",
        provider: "gemini",
        model: "gemini-flash-latest",
        timeout_seconds: 5,
    })
    .await
    .expect_err("no answer");

    let error = error.downcast_ref::<AiError>().expect("an AI error");
    assert!(matches!(error, AiError::Connection(_)));
    assert!(error.is_transient());
}

#[laravel::test(app = app_with_a_fake_gemini)]
async fn a_provider_without_a_client_is_never_reached(_app: Application) {
    let fake = http::fake();

    let error = client::send(&Prompt {
        instructions: "Answer.",
        schema: None,
        text: "Hi",
        provider: "openai",
        model: "gpt",
        timeout_seconds: 5,
    })
    .await
    .expect_err("no client");

    assert_eq!(
        error.downcast_ref::<AiError>(),
        Some(&AiError::UnsupportedProvider("openai".to_owned()))
    );
    fake.assert_nothing_sent();
}
