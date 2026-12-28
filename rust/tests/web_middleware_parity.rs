//! What the web middleware and the timebox add around the app's routes, against what
//! `tests/fixtures/web-middleware.json` recorded.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::time::{Duration, Instant};

use app::http::middleware::login_key;
use app::models::User;
use app::support::{timebox, vite};
use laravel::db::{self, values};
use laravel::hash;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::support::root_without_a_build;

const LIMITER_HEADERS: [&str; 4] = [
    "x-ratelimit-limit",
    "x-ratelimit-remaining",
    "retry-after",
    "x-ratelimit-reset",
];

/// How long a refusal takes at least.
const TIMEBOX: Duration = Duration::from_millis(200);

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/web-middleware.json")).expect("the fixture")
}

fn cases<'a>(fixture: &'a Value, name: &str) -> &'a [Value] {
    fixture[name].as_array().expect("cases")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

#[laravel::test]
async fn requests_are_counted_and_refused_as_recorded(app: Application) -> laravel::Result<()> {
    let _nothing = laravel::http::client::fake();
    let _mails = laravel::mail::fake();
    let fixture = fixture();
    let mut at = text(&fixture, "at").parse::<Timestamp>()?;
    app.travel_to(at);
    let users = [
        User::factory().onboarded().create().await?,
        User::factory().onboarded().create().await?,
    ];
    let mut mismatches = Vec::new();

    for (number, recorded) in cases(&fixture, "requests").iter().enumerate() {
        at += recorded["after"].as_i64().expect("seconds").seconds();
        app.travel_to(at);
        let is_json = recorded["json"] == true;
        let mut request = app
            .request(
                text(recorded, "method").parse().expect("a method"),
                text(recorded, "uri"),
            )
            .json(&recorded["body"])
            .header("accept", if is_json { "application/json" } else { "text/html" })
            .header("referer", "http://localhost/start");
        if let Some(user) = recorded["user"].as_u64() {
            request = request.acting_as(&users[usize::try_from(user).expect("an index")]);
        }

        let response = request.await;
        let status = response.status().as_u16();
        let rust = json!({
            "status": status,
            "message": if is_json && status == 429 { response.json()["message"].clone() } else { Value::Null },
            "limiter": LIMITER_HEADERS.map(|name| response.header(name).map(str::to_owned)),
        });
        let expected =
            json!({ "status": recorded["status"], "message": recorded["message"], "limiter": recorded["limiter"] });
        if rust != expected {
            mismatches.push(format!(
                "#{number} {} {}: actual {rust}, recorded {expected}",
                recorded["user"], recorded["uri"]
            ));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} mismatches\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

/// The keys themselves may differ: a few letters are spelled another way than in the recording,
/// such as the Hebrew alef.
#[test]
fn sign_ins_share_a_count_for_the_addresses_recorded_together() {
    let fixture = fixture();
    let mut rust_by_recorded: HashMap<&str, HashSet<String>> = HashMap::new();
    let mut recorded_by_rust: HashMap<String, HashSet<&str>> = HashMap::new();
    for case in cases(&fixture, "emails") {
        let recorded = text(case, "key");
        let rust = login_key(text(case, "email"), "127.0.0.1");
        rust_by_recorded.entry(recorded).or_default().insert(rust.clone());
        recorded_by_rust.entry(rust).or_default().insert(recorded);
    }

    rust_by_recorded.retain(|_, keys| keys.len() > 1);
    recorded_by_rust.retain(|_, keys| keys.len() > 1);
    assert!(
        rust_by_recorded.is_empty(),
        "apart in the app alone: {rust_by_recorded:#?}"
    );
    assert!(
        recorded_by_rust.is_empty(),
        "together in the app alone: {recorded_by_rust:#?}"
    );
}

/// Otherwise each way to write an address would get five attempts of its own at the same account.
#[test]
fn sign_ins_share_a_count_for_the_ways_to_write_an_address_mysql_does_not_tell_apart() {
    let fixture = fixture();
    let key = |inserted: &str| login_key(&format!("jo{inserted}se@example.com"), "127.0.0.1");
    let mut apart = Vec::new();

    for ignored in text(&fixture, "ignored").chars() {
        if key(&ignored.to_string()) != key("") {
            apart.push(format!("U+{:04X}", u32::from(ignored)));
        }
    }
    for (letter, same) in fixture["same_letter"].as_object().expect("letters") {
        for character in same.as_str().expect("characters").chars() {
            if key(&character.to_string()) != key(letter) {
                apart.push(format!("U+{:04X} and {letter}", u32::from(character)));
            }
        }
    }

    assert!(apart.is_empty(), "{}: {apart:?}", apart.len());
}

#[laravel::test]
async fn refusals_wait_the_timebox_out_where_recorded(app: Application) -> laravel::Result<()> {
    let _mails = laravel::mail::fake();
    let fixture = fixture();
    let mut reader = User::factory().without_two_factor().onboarded().create().await?;
    update!(reader {
        email: "reader@example.com"
    })
    .await?;

    for recorded in cases(&fixture, "waits") {
        let name = text(recorded, "name");
        let body = &recorded["body"];
        if body["token"] == "valid" {
            db::table("password_reset_tokens").delete().await?;
            db::table("password_reset_tokens")
                .insert(values! {
                    email: &reader.email,
                    token: hash::make("valid").await?,
                    created_at: laravel::now().timestamp(),
                })
                .await?;
        }
        let mut request = app
            .request("POST".parse().expect("a method"), text(recorded, "uri"))
            .json(body);
        if recorded["signed_in"] == true {
            request = request.acting_as(&reader);
        }

        let started = Instant::now();
        let response = request.await;
        let took = started.elapsed();
        assert_eq!(response.status().as_u16(), recorded["status"], "{name}");
        // Not the other way round: a busy machine makes any request slow.
        if recorded["waits"] == true {
            assert!(took >= TIMEBOX, "{name} took {took:?}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_timebox_waits_for_errors_and_whatever_does_not_return_early(_app: Application) {
    for (result, waits) in [(Ok(true), false), (Ok(false), true), (Err(laravel::abort(422)), true)] {
        let started = Instant::now();
        let _ = timebox::call(async { result }, |early| *early).await;

        assert_eq!(started.elapsed() >= TIMEBOX, waits);
    }
}

/// The app's root with the fixture's manifest as its build. The test removes it.
fn with_the_build() -> Application {
    let root = root_without_a_build();
    fs::create_dir_all(root.join("public/build")).expect("a folder");
    fs::write(
        root.join("public/build/manifest.json"),
        fixture()["manifest"].to_string(),
    )
    .expect("the manifest");

    app::testing::configure()
        .with_env("APP_BASE_PATH", root.to_string_lossy())
        .create()
}

#[laravel::test(app = with_the_build)]
async fn pages_preload_the_recorded_assets(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let version = laravel::config().app.base_path.join("public/build/manifest.json");
    let version = format!("{:032x}", twox_hash::XxHash3_128::oneshot(&fs::read(version)?));
    let mut mismatches = Vec::new();

    for recorded in cases(&fixture, "pages") {
        let uri = text(recorded, "uri");
        let mut request = app.get(uri).header("accept", "text/html");
        if recorded["as"] == "inertia" {
            request = request
                .header("x-inertia", "true")
                .header("x-inertia-version", &version);
        }
        let response = request.await;
        let rust = json!({ "status": response.status().as_u16(), "link": response.header("link") });
        let expected = json!({ "status": recorded["status"], "link": recorded["link"] });
        if rust != expected {
            mismatches.push(format!("{uri} {}: actual {rust}, recorded {expected}", recorded["as"]));
        }
    }
    for recorded in cases(&fixture, "tags") {
        let entries: Vec<String> = serde_json::from_value(recorded["entries"].clone())?;
        let rust = vite::tags(&entries);
        if json!(rust.lines().collect::<Vec<_>>()) != recorded["tags"] {
            mismatches.push(format!("{entries:?}: actual {rust}, recorded {}", recorded["tags"]));
        }
    }
    fs::remove_dir_all(&laravel::config().app.base_path)?;

    assert!(
        mismatches.is_empty(),
        "{} mismatches\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}
