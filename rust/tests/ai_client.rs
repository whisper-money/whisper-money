//! The model client against what laravel/ai sends and reads: every case of
//! `fixtures/ai-prompts-by-php.json`, prompted through a faked Gemini, Ollama or OpenAI-compatible
//! endpoint that answers as PHP's fake did. No provider is ever reached.

use app::services::ai::client::{self, AiError, Prompt};
use laravel::http::client as http;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/ai-prompts-by-php.json");

/// The providers as the fixture generator configured them.
fn app_with_fake_providers() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "fixture-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("OLLAMA_API_KEY", "")
        .with_env("OLLAMA_URL", "http://ollama.test:11434/")
        .with_env("OPENAI_COMPATIBLE_API_KEY", "compat-key")
        .with_env("OPENAI_COMPATIBLE_URL", "https://compat.test/v1/")
        .create()
}

fn app_with_a_keyed_ollama() -> Application {
    app::testing::configure()
        .with_env("OLLAMA_API_KEY", "proxy-key")
        .with_env("OLLAMA_URL", "http://ollama.test:11434")
        .create()
}

fn app_without_an_openai_compatible_url() -> Application {
    app::testing::configure()
        .with_env("OPENAI_COMPATIBLE_URL", " ")
        .create()
}

fn error_kind(error: &AiError) -> &'static str {
    match error {
        AiError::Connection { .. } => "connection",
        AiError::RateLimited { .. } => "rate_limited",
        AiError::Overloaded { .. } => "overloaded",
        AiError::InsufficientCredits { .. } => "insufficient_credits",
        AiError::InvalidApiKey { .. } => "invalid_api_key",
        AiError::Request { .. } => "request",
        AiError::Response(_) => "response",
        AiError::InvalidArgument(_) => "invalid_argument",
        AiError::UnsupportedProvider(_) => "unsupported_provider",
    }
}

#[laravel::test(app = app_with_fake_providers)]
async fn prompts_match_the_ones_php_sends(_app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let instructions = fixture["instructions"].as_str().expect("the instructions");
    let plain_instructions = fixture["plain_instructions"].as_str().expect("the plain instructions");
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

        let structured = case["structured_prompt"] == true;
        let answer = client::send(&Prompt {
            instructions: if structured { instructions } else { plain_instructions },
            schema: structured.then_some(&schema),
            text: case["text"].as_str().expect("a text"),
            provider: case["provider"].as_str().expect("a provider"),
            model: case["model"].as_str().expect("a model"),
            timeout_seconds: client::DEFAULT_TIMEOUT_SECONDS,
        })
        .await;

        let sent: Vec<Value> = fake
            .sent()
            .iter()
            .map(|request| {
                json!({
                    "url": request.url(),
                    // Gemini's key: the others send theirs as a bearer token.
                    "key": request.header("x-goog-api-key"),
                    "authorization": request.header("authorization"),
                    "content_type": request.header("content-type"),
                    "body": String::from_utf8_lossy(request.body()),
                })
            })
            .collect();
        if Value::Array(sent.clone()) != case["sent"] {
            mismatches.push(format!(
                "{name}: sent {} where PHP sent {}",
                Value::Array(sent),
                case["sent"]
            ));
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

#[laravel::test(app = app_with_fake_providers)]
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
    assert!(matches!(error, AiError::Connection { .. }));
    assert_eq!(error.to_string(), "Could not connect to AI provider [gemini].");
    assert!(error.is_transient());
}

#[laravel::test(app = app_with_fake_providers)]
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

#[laravel::test(app = app_with_a_keyed_ollama)]
async fn an_ollama_behind_a_proxy_gets_its_key_as_a_bearer_token(_app: Application) -> laravel::Result<()> {
    let fake = http::fake().with(
        "*",
        http::response().json(json!({ "message": { "role": "assistant", "content": "Hi." } })),
    );

    let answer = client::send(&Prompt {
        instructions: "Answer.",
        schema: None,
        text: "Hi",
        provider: "ollama",
        model: "gemma3:12b",
        timeout_seconds: 5,
    })
    .await?;

    assert_eq!(answer.text, "Hi.");
    fake.assert_sent(|request| {
        request.url() == "http://ollama.test:11434/api/chat"
            && request.header("authorization") == Some("Bearer proxy-key")
    });

    Ok(())
}

#[laravel::test(app = app_without_an_openai_compatible_url)]
async fn an_openai_compatible_endpoint_without_a_url_fails_before_sending(_app: Application) {
    let fake = http::fake();

    let error = client::send(&Prompt {
        instructions: "Answer.",
        schema: None,
        text: "Hi",
        provider: "openai-compatible",
        model: "orcarouter/auto",
        timeout_seconds: 5,
    })
    .await
    .expect_err("no URL");

    let error = error.downcast_ref::<AiError>().expect("an AI error");
    assert_eq!(
        error.to_string(),
        "The [openai-compatible] openai-compatible provider requires a 'url' to be configured."
    );
    assert_eq!(error.stored_class(), "InvalidArgumentException");
    assert!(!error.is_transient());
    fake.assert_nothing_sent();
}
