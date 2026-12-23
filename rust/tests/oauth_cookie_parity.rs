//! Passport's `laravel_token` cookie against PHP: random cookies, whole and spoiled, sent to
//! `/api/v1` and `/mcp/oauth` as `fixtures/oauth-cookie-by-php.php` sent them to PHP; and the
//! requests that forget it.

use std::net::Ipv4Addr;

use app::models::User;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{first_difference, replay};

const FIXTURE: &str = include_str!("fixtures/oauth-cookie-by-php.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture")
}

fn with_phps_key() -> Application {
    app::testing::configure()
        .with_env("APP_KEY", fixture()["key"].as_str().expect("the key"))
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .create()
}

/// Rust's answer as the fixture records PHP's. Past the guard, the MCP server isn't ported: a `501`.
async fn seen(request: laravel::testing::TestRequest, scenario: &Value) -> Value {
    let mut request = request;
    for (name, value) in scenario["headers"].as_object().expect("headers") {
        request = request.header(name.as_str(), value.as_str().expect("a header"));
    }
    if let Some(cookie) = scenario["cookie"].as_str() {
        request = request.header("Cookie", format!("laravel_token={}", cookie.replace('=', "%3D")));
    }
    let response = request.await;

    match response.status().as_u16() {
        200 | 501 => json!({ "status": 200 }),
        status => json!({
            "status": status,
            "challenge": response.header("www-authenticate"),
            "json": serde_json::from_str::<Value>(&response.text()).unwrap_or(Value::Null),
        }),
    }
}

#[laravel::test(app = with_phps_key)]
async fn the_cookie_opens_what_it_opens_on_php(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let scenarios = fixture["scenarios"].as_array().expect("scenarios");
    let mut mismatches = Vec::new();
    let mut let_in = 0;

    for (index, scenario) in scenarios.iter().enumerate() {
        let ip = Ipv4Addr::from_bits(0x0a00_0000 + u32::try_from(index).expect("a few hundred"));
        let at: Timestamp = scenario["at"].as_str().expect("a time").parse().expect("a time");
        app.travel_to(at);
        replay(&scenario["inserts"]).await?;

        let api = seen(app.get("/api/v1/spaces").with_ip(ip), scenario).await;
        let ping = app
            .post("/mcp/oauth")
            .header("Content-Type", "application/json")
            .body(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
        let mcp = seen(ping, scenario).await;
        let_in += usize::from(mcp["status"] == 200);
        for (surface, rust) in [("api", api), ("mcp", mcp)] {
            if let Some(difference) = first_difference(surface, &rust, &scenario[surface]) {
                mismatches.push(format!("#{index} ({}): {difference}", scenario["made"]));
            }
        }
    }

    assert!(let_in > 50, "only {let_in} cookies were let in");
    assert!(
        mismatches.is_empty(),
        "{} mismatches in {} cookies:\n{}",
        mismatches.len(),
        scenarios.len(),
        mismatches.join("\n")
    );

    Ok(())
}

#[laravel::test]
async fn the_cookie_rust_sets_opens_the_mcp_server_with_its_csrf_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let refreshed = app.post("/oauth/token/refresh").acting_as(&user).await;
    let sent = |name: &str| {
        refreshed
            .headers()
            .get_all("set-cookie")
            .iter()
            .find_map(|cookie| {
                cookie
                    .to_str()
                    .ok()?
                    .strip_prefix(name)?
                    .strip_prefix('=')?
                    .split(';')
                    .next()
            })
            .expect("a cookie")
            .to_owned()
    };
    let cookie = format!("laravel_token={}", sent("laravel_token"));
    let csrf = sent("XSRF-TOKEN").replace("%3D", "=");
    let ping = || {
        app.post("/mcp/oauth")
            .header("Accept", "application/json")
            .header("Cookie", cookie.as_str())
    };

    ping().header("X-XSRF-TOKEN", csrf).await.assert_status(501);
    ping().await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn signing_out_forgets_the_cookie(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/logout")
        .acting_as(&user)
        .cookie("laravel_token", "a token")
        .await
        .assert_cookie_expired("laravel_token");
    app.delete("/settings/profile")
        .acting_as(&user)
        .cookie("laravel_token", "a token")
        .form([("password", "password")])
        .await
        .assert_guest()
        .assert_cookie_expired("laravel_token");

    let had_none = app.post("/logout").acting_as(&User::factory().create().await?).await;
    assert_eq!(had_none.cookie("laravel_token"), None);

    Ok(())
}
