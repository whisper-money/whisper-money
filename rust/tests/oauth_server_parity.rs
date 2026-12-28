//! The OAuth server against PHP's: random authorization requests, the consent screens they show and
//! what those answer, and random token requests with codes and refresh tokens Passport issued, with
//! the rows PHP had. `fixtures/oauth-server.json` recorded PHP's answers.
//!
//! The other way round, that PHP takes what Rust issues, is proven by writing: from the same
//! contents, salt and IV, Rust writes the bytes PHP wrote.

use std::net::Ipv4Addr;
use std::sync::LazyLock;

use app::models::User;
use app::services::oauth::access_token::AccessToken;
use app::services::oauth::tokens::{self, CodePayload, RefreshPayload};
use app::services::oauth::{defuse, keys};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::support::{enable_banking_key, first_difference, provider_replay, replay};

const FIXTURE: &str = include_str!("fixtures/oauth-server.json");

static RECORDED: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(FIXTURE).expect("the fixture"));

fn server(subscriptions: &'static str) -> Application {
    let private_key = std::fs::read_to_string(enable_banking_key()).expect("a key");
    let public_key = std::process::Command::new("openssl")
        .args(["pkey", "-pubout", "-in", enable_banking_key()])
        .output()
        .expect("openssl reads the key");

    app::testing::configure()
        .with_env("APP_KEY", text(&RECORDED, "encryption_key"))
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "http://localhost")
        .with_env("DEMO_EMAIL", "demo@example.test")
        .with_env("PRESS_EMAIL", "press@example.test")
        .with_env("PASSPORT_PRIVATE_KEY", private_key)
        .with_env(
            "PASSPORT_PUBLIC_KEY",
            String::from_utf8(public_key.stdout).expect("a PEM"),
        )
        .with_env("SUBSCRIPTIONS_ENABLED", subscriptions)
        .create()
}

fn with_plans() -> Application {
    server("true")
}

fn without_plans() -> Application {
    server("false")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

fn list(key: &str) -> &'static Vec<Value> {
    RECORDED[key].as_array().expect(key)
}

fn sealed_json(sealed: &str) -> Value {
    let payload = defuse::decrypt(sealed, &keys::encryption_key().expect("a key")).expect("a sealed payload");

    serde_json::from_str(&payload).expect("a JSON payload")
}

fn minutes(from: f64, to: f64) -> Value {
    #[allow(clippy::cast_possible_truncation, reason = "a year of minutes")]
    let minutes = ((to - from) / 60.0).round() as i64;

    json!(minutes)
}

fn now() -> f64 {
    #[allow(clippy::cast_precision_loss, reason = "a time of this era")]
    let now = laravel::now().timestamp().as_microsecond() as f64;

    now / 1e6
}

/// The answer as the fixture records PHP's: a code opened, its ID by its length.
fn seen(response: &TestResponse) -> Value {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new("([?&]code=)([0-9a-f]+)").expect("a pattern"));
    let location = response.header("location");
    let code = location.and_then(|location| CODE.captures(location)).map(|found| {
        let mut code = sealed_json(&found[2]);
        code["auth_code_id"] = json!(text(&code, "auth_code_id").len());
        code["expire_time"] = minutes(now(), code["expire_time"].as_f64().expect("a time"));
        code
    });

    json!({
        "status": response.status().as_u16(),
        "location": location.map(|location| CODE.replace(location, "$1<code>")),
        "code": code,
        "json": serde_json::from_str::<Value>(&response.text()).unwrap_or(Value::Null),
        "headers": {
            "type": response.header("content-type"),
            "challenge": response.header("www-authenticate"),
            "pragma": response.header("pragma"),
            "frames": response.header("x-frame-options"),
            "policy": response.header("content-security-policy"),
        },
    })
}

/// A content type is compared but for its charset's case, and not on a redirect, whose body is
/// nothing on Rust and an HTML link on PHP.
fn comparable(answer: &Value) -> Value {
    let mut answer = answer.clone();
    let is_redirect = answer["status"] == 302;
    let kind = &mut answer["headers"]["type"];
    *kind = match kind.as_str() {
        Some(kind) if !is_redirect => json!(kind.to_lowercase()),
        _ => Value::Null,
    };

    answer
}

fn screen(html: &str) -> String {
    static STEPS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
            (r"(?s)<!--.*?-->", ""),
            (r#"<(link rel="(preload|modulepreload|stylesheet)"|script type="module")[^>]*/(build|resources|@vite)/[^>]*>(</script>)?"#, ""),
            (r#"(name="(?:_token|auth_token)" value=")[^"]*"#, "$1"),
            (r"textContent = .*?;", ""),
            (r"\s+", " "),
            ("> ", ">"),
            (" <", "<"),
        ]
        .into_iter()
        .map(|(pattern, with)| (Regex::new(pattern).expect("a pattern"), with))
        .collect()
    });

    STEPS
        .iter()
        .fold(html.to_owned(), |html, (pattern, with)| {
            pattern.replace_all(&html, *with).into_owned()
        })
        .trim()
        .to_owned()
}

fn report(what: &str, mismatches: &[String], of: usize) {
    assert!(of > 100, "only {of} {what}");
    assert!(
        mismatches.is_empty(),
        "{} mismatches in {of} {what}:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

async fn authorize_as_recorded(app: Application, subscriptions: bool) -> laravel::Result<()> {
    static AUTH_TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"name="auth_token" value="([^"]+)""#).expect("a pattern"));
    let scenarios = list("authorizations")
        .iter()
        .enumerate()
        .filter(|(_, scenario)| scenario["subscriptions"] == subscriptions);
    let (mut mismatches, mut compared) = (Vec::new(), 0);

    for (index, scenario) in scenarios {
        compared += 1;
        app.travel_to(text(scenario, "at").parse::<Timestamp>().expect("a time"));
        // The shared accounts keep their address from one scenario to the next.
        db::table("users").delete().await?;
        replay(&scenario["inserts"]).await?;
        let user = User::find(text(scenario, "user").parse::<laravel::str::Uuid>().expect("an ID"))
            .await?
            .expect("the user");
        let mut differs = |what: &str, rust: &Value, recorded: &Value| {
            if let Some(difference) = first_difference(what, rust, recorded) {
                mismatches.push(format!("#{index} {}: {difference}", text(scenario, "uri")));
            }
        };

        let mut request = app
            .get(text(scenario, "uri"))
            .cookie("appearance", text(scenario, "appearance"));
        if scenario["guest"] == false {
            request = request.acting_as(&user);
        }
        let shown = request.await;
        differs("answer", &comparable(&seen(&shown)), &comparable(&scenario["answer"]));
        let Some(recorded_screen) = scenario["screen"].as_str() else {
            continue;
        };

        let html = shown.text();
        if let Some(recorded) = scenario["html"].as_str() {
            differs("html", &json!(screen(&html)), &json!(recorded));
        }
        let hash = hex::encode(Sha256::digest(screen(&html)));
        differs("screen", &json!(hash), &json!(recorded_screen));

        let decision = &scenario["decision"];
        let request = if decision["method"] == "POST" {
            app.post("/oauth/authorize")
        } else {
            app.delete("/oauth/authorize")
        };
        let token = AUTH_TOKEN
            .captures(&html)
            .map_or_else(String::new, |found| found[1].to_owned());
        let input = match text(decision, "sends") {
            "as shown" => json!({ "auth_token": token }),
            "another token" => json!({ "auth_token": "another" }),
            _ => json!({}),
        };
        let decided = request.acting_as(&user).with_cookies_from(&shown).form(&input).await;
        let rust = if decided.status().as_u16() == 403 {
            json!({ "status": 403 })
        } else {
            comparable(&seen(&decided))
        };
        let recorded = &decision["answer"];
        let recorded = if recorded["status"] == 403 {
            recorded.clone()
        } else {
            comparable(recorded)
        };
        differs("decision", &rust, &recorded);
    }
    report("authorizations", &mismatches, compared);

    Ok(())
}

#[laravel::test(app = with_plans)]
async fn an_app_is_authorized_as_recorded_with_plans(app: Application) -> laravel::Result<()> {
    authorize_as_recorded(app, true).await
}

#[laravel::test(app = without_plans)]
async fn an_app_is_authorized_as_recorded_without_plans(app: Application) -> laravel::Result<()> {
    authorize_as_recorded(app, false).await
}

/// The tokens of an answer opened, as the fixture records PHP's. The access token has to open this
/// very server.
async fn opened(issued: &Value) -> laravel::Result<Value> {
    let jwt = text(issued, "access_token");
    let claims: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(jwt.split('.').nth(1).expect("claims"))
            .expect("base64"),
    )
    .expect("JSON");
    let issued_at = claims["iat"].as_f64().expect("a time");
    let has_user = claims["sub"] != claims["aud"];
    assert_eq!(AccessToken::authenticate(jwt).await?.is_some(), has_user);
    let refresh = issued["refresh_token"].as_str().map(|sealed| {
        let refresh = sealed_json(sealed);
        json!({
            "client_id": refresh["client_id"], "user_id": refresh["user_id"], "scopes": refresh["scopes"],
            "refresh_token_id": text(&refresh, "refresh_token_id").len(),
            "linked": refresh["access_token_id"] == claims["jti"],
            "lasts": minutes(issued_at, refresh["expire_time"].as_f64().expect("a time")),
        })
    });

    Ok(json!({
        "keys": issued.as_object().expect("an object").keys().collect::<Vec<_>>(),
        "token_type": issued["token_type"],
        "expires_in": minutes(0.0, issued["expires_in"].as_f64().expect("seconds")),
        "access": {
            "aud": claims["aud"], "sub": claims["sub"], "scopes": claims["scopes"],
            "jti": text(&claims, "jti").len(),
            "lasts": minutes(issued_at, claims["exp"].as_f64().expect("a time")),
        },
        "refresh": refresh,
    }))
}

/// The rows of the exchange's clients, an ID PHP's rows didn't have named `new`.
async fn rows_left(exchange: &Value) -> laravel::Result<Value> {
    let known = exchange["inserts"].to_string();
    let named = |rows: Vec<Value>| {
        let mut rows: Vec<Value> = rows
            .into_iter()
            .map(|mut row| {
                for key in ["id", "access_token_id"] {
                    if row[key].as_str().is_some_and(|id| !known.contains(id)) {
                        row[key] = json!("new");
                    }
                }
                row
            })
            .collect();
        rows.sort_by_key(|row| text(row, "id").to_owned());
        rows
    };
    let clients = exchange["clients"].as_array().expect("clients");
    let clients: Vec<&str> = clients.iter().filter_map(Value::as_str).collect();
    let clients = clients.join("', '");
    let user = text(exchange, "user");

    Ok(json!({
        "codes": provider_replay::rows(format!("SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'revoked', revoked)) AS CHAR), '[]') FROM oauth_auth_codes WHERE user_id = '{user}'")).await?,
        "access": named(provider_replay::rows(format!(
            "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'user_id', user_id, 'client_id', client_id, 'name', name, 'scopes', scopes, \
             'revoked', revoked, 'lasts', CAST(ROUND(TIMESTAMPDIFF(SECOND, created_at, expires_at) / 60) AS SIGNED))) AS CHAR), '[]') \
             FROM oauth_access_tokens WHERE client_id IN ('{clients}')"
        )).await?),
        "refresh": named(provider_replay::rows(
            "SELECT COALESCE(CAST(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'access_token_id', access_token_id, 'revoked', revoked)) AS CHAR), '[]') FROM oauth_refresh_tokens".to_owned()
        ).await?),
    }))
}

#[laravel::test(app = without_plans)]
async fn a_token_request_is_answered_as_recorded(app: Application) -> laravel::Result<()> {
    let mut mismatches = Vec::new();

    for (index, exchange) in list("exchanges").iter().enumerate() {
        app.travel_to(text(exchange, "at").parse::<Timestamp>().expect("a time"));
        db::table("oauth_refresh_tokens").delete().await?;
        replay(&exchange["inserts"]).await?;

        let kind = if exchange["json"] == true {
            "application/json"
        } else {
            "application/x-www-form-urlencoded"
        };
        let mut request = app
            .post("/oauth/token")
            .with_ip(Ipv4Addr::from_bits(
                0x0a00_0000 + u32::try_from(index).expect("a few hundred"),
            ))
            .header("Content-Type", kind)
            .body(text(exchange, "body"));
        if let Some(authorization) = exchange["authorization"].as_str() {
            request = request.header("Authorization", authorization);
        }
        let response = request.await;
        let mut rust = comparable(&seen(&response));
        if rust["status"] == 200 {
            rust["json"] = opened(&rust["json"]).await?;
        }
        rust["caches"] = json!(
            response
                .header("cache-control")
                .filter(|header| header.contains("no-store"))
                .map(|_| "no-store")
        );

        let recorded = comparable(&exchange["answer"]);
        let left = rows_left(exchange).await?;
        for (what, rust, recorded) in [("answer", &rust, &recorded), ("left", &left, &exchange["left"])] {
            if let Some(difference) = first_difference(what, rust, recorded) {
                mismatches.push(format!("#{index} ({}): {difference}", text(exchange, "spoiled")));
            }
        }
    }
    report("exchanges", &mismatches, list("exchanges").len());

    Ok(())
}

/// Rust seals what PHP sealed into the same bytes, and writes a token's claims as PHP does, so PHP
/// takes the codes and tokens Rust issues.
#[test]
fn codes_and_tokens_are_written_byte_for_byte_as_recorded() {
    let key = URL_SAFE_NO_PAD
        .decode(
            text(&RECORDED, "encryption_key")
                .trim_start_matches("base64:")
                .trim_end_matches('='),
        )
        .expect("base64");
    let (mut codes, mut refresh_tokens) = (0, 0);

    for sealed in list("sealed") {
        let sealed = sealed.as_str().expect("hex");
        let json = defuse::decrypt(sealed, &key).expect("PHP's payload");
        let written = if json.contains("auth_code_id") {
            codes += 1;
            tokens::payload_json(&serde_json::from_str::<CodePayload>(&json).expect("a code"))
        } else {
            refresh_tokens += 1;
            tokens::payload_json(&serde_json::from_str::<RefreshPayload>(&json).expect("a refresh token"))
        };
        assert_eq!(written.expect("JSON"), json);

        let bytes = hex::decode(sealed).expect("hex");
        let (salt, iv) = (bytes[4..36].try_into().unwrap(), bytes[36..52].try_into().unwrap());
        assert_eq!(defuse::encrypt_with(&json, &key, &salt, &iv), sealed);
    }
    assert!(
        codes > 20 && refresh_tokens > 20,
        "{codes} codes, {refresh_tokens} refresh tokens"
    );

    let time = |value: &Value| {
        #[allow(clippy::cast_possible_truncation, reason = "microseconds of this era")]
        let microseconds = (value.as_f64().expect("a time") * 1e6).round() as i64;
        Timestamp::from_microsecond(microseconds).expect("a time")
    };
    for claims in list("claims") {
        let recorded: Value = serde_json::from_str(claims.as_str().expect("JSON")).expect("JSON");
        let scopes: Vec<String> = serde_json::from_value(recorded["scopes"].clone()).expect("scopes");
        let rust = tokens::claims(
            text(&recorded, "aud"),
            text(&recorded, "jti"),
            time(&recorded["iat"]),
            time(&recorded["exp"]),
            text(&recorded, "sub"),
            &scopes,
        );
        // PHP reads the clock again for `nbf`.
        let recorded = claims.as_str().expect("JSON").replace(
            &format!("\"nbf\":{}", recorded["nbf"]),
            &format!("\"nbf\":{}", recorded["iat"]),
        );
        assert_eq!(rust, recorded);
    }
}
