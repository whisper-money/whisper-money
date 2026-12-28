//! OAuth access tokens: random tokens Passport minted (live, expired, revoked, without their row,
//! of deleted users and unusable clients) and forged ones, sent to `/api/v1` and `/mcp/oauth` over
//! the recorded rows, comparing who gets in, how the others are refused and the usage row left; and
//! the discovery documents. `fixtures/oauth-access-tokens.json` recorded the answers.

use std::net::Ipv4Addr;

use crate::support::{first_difference, replay};
use app::models::ApiRequest;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/oauth-access-tokens.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture")
}

/// The app verifying with the recorded key, written on one line as an environment variable holds
/// it.
fn verifying_recorded_tokens() -> Application {
    let key = fixture()["public_key"].as_str().expect("the key").replace('\n', "\\n");

    app::testing::configure()
        .with_env("PASSPORT_PUBLIC_KEY", key)
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .create()
}

fn with_an_authorization_server() -> Application {
    app::testing::configure()
        .with_env("MCP_AUTHORIZATION_SERVER", "https://oauth.whisper.money")
        .create()
}

fn text<'a>(scenario: &'a Value, key: &str) -> &'a str {
    scenario[key].as_str().expect(key)
}

fn made_at(scenario: &Value) -> Timestamp {
    text(scenario, "at").parse().expect("a time")
}

fn seen(response: &laravel::testing::TestResponse) -> Value {
    json!({
        "status": response.status().as_u16(),
        "location": response.header("location"),
        "challenge": response.header("www-authenticate"),
        "json": serde_json::from_str::<Value>(&response.text()).unwrap_or(Value::Null),
    })
}

/// The API caps the requests of one IP address, which the recording never reached: its counters
/// were emptied before each request.
async fn call_api(app: &Application, scenario: &Value, ip: Ipv4Addr) -> laravel::Result<Value> {
    ApiRequest::query().delete().await?;
    let response = app
        .get("/api/v1/spaces")
        .with_ip(ip)
        .header("Accept", "application/json")
        .header("Authorization", text(scenario, "authorization"))
        .await;
    let mut seen = seen(&response);
    seen["recorded"] = ApiRequest::query().first().await?.map_or(Value::Null, |row| {
        json!({
            "user_id": row.user_id,
            "endpoint": row.endpoint,
            "oauth_client_id": row.oauth_client_id,
            "status": row.status,
            "credential": row.credential,
        })
    });

    Ok(seen)
}

/// The answer as the fixture records it: past the token check it is the MCP server's
/// (`mcp_parity.rs`), and a `403` for a client that doesn't take JSON is a page.
async fn call_mcp(app: &Application, scenario: &Value) -> Value {
    let response = app
        .post("/mcp/oauth")
        .header("Accept", text(scenario, "accept"))
        .header("Authorization", text(scenario, "authorization"))
        .header("Content-Type", "application/json")
        .body(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .await;
    if response.status().as_u16() == 200 {
        return json!({ "status": 200 });
    }
    let mut seen = seen(&response);
    if scenario["mcp"].get("json").is_none() {
        seen.as_object_mut().expect("an object").remove("json");
    }

    seen
}

#[laravel::test(app = verifying_recorded_tokens)]
async fn each_token_opens_what_was_recorded(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let scenarios = fixture["scenarios"].as_array().expect("scenarios");
    let mut mismatches = Vec::new();

    for (index, scenario) in scenarios.iter().enumerate() {
        let ip = Ipv4Addr::from_bits(0x0a00_0000 + u32::try_from(index).expect("a few hundred"));
        app.travel_to(made_at(scenario));
        replay(&scenario["inserts"]).await?;

        let api = call_api(&app, scenario, ip).await?;
        let mcp = call_mcp(&app, scenario).await;
        for (surface, rust) in [("api", api), ("mcp", mcp)] {
            if let Some(difference) = first_difference(surface, &rust, &scenario[surface]) {
                mismatches.push(format!("#{index} ({}): {difference}", text(scenario, "spoiled")));
            }
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} mismatches in {} tokens:\n{}",
        mismatches.len(),
        scenarios.len(),
        mismatches.join("\n")
    );

    Ok(())
}

#[laravel::test(app = verifying_recorded_tokens)]
async fn a_token_is_only_good_between_its_dates(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let scenario = fixture["scenarios"]
        .as_array()
        .expect("scenarios")
        .iter()
        .find(|scenario| scenario["api"]["status"] == 200)
        .expect("a recorded token that is accepted");
    let made_at = made_at(scenario);
    replay(&scenario["inserts"]).await?;

    for (at, status) in [
        (made_at - 1.hour(), 401),
        (made_at, 200),
        (made_at + (24 * 366).hours(), 401),
    ] {
        app.travel_to(at);

        assert_eq!(
            call_api(&app, scenario, Ipv4Addr::LOCALHOST).await?["status"],
            status,
            "at {at}"
        );
    }

    Ok(())
}

/// The recorded documents with the authorization server set to `server`, by URL.
async fn assert_documents(app: &Application, server: &Value) {
    let fixture = fixture();
    let documents = fixture["documents"].as_array().expect("documents");
    for document in documents
        .iter()
        .filter(|document| &document["authorization_server"] == server)
    {
        let url = format!("{}{}", text(document, "origin"), text(document, "path"));

        app.get(&url)
            .await
            .assert_ok()
            .assert_exact_json(document["json"].clone());
    }
}

#[laravel::test]
async fn the_discovery_documents_stay_on_the_host_they_are_read_from(app: Application) {
    assert_documents(&app, &Value::Null).await;
}

#[laravel::test(app = with_an_authorization_server)]
async fn the_configured_authorization_server_is_the_issuer(app: Application) {
    assert_documents(&app, &json!("https://oauth.whisper.money")).await;
}
