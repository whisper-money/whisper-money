//! The "remember me" cookie the PHP app wrote, which browsers still hold: the cookies of
//! `fixtures/remember-cookie.json`, whole and spoiled, sign in whom they were recorded to.

use app::http::middleware::LEGACY_REMEMBER_COOKIE;
use app::models::User;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support::replay;

const FIXTURE: &str = include_str!("fixtures/remember-cookie.json");
const RUST_COOKIE: &str = "remember_web";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture")
}

fn with_recorded_key() -> Application {
    app::testing::configure()
        .with_env("APP_KEY", fixture()["key"].as_str().expect("the key"))
        .create()
}

/// The recorded user, who has two-factor authentication on.
async fn remembered_user(inserts: &Value) -> laravel::Result<User> {
    User::query().delete().await?;
    replay(inserts).await?;

    Ok(User::query().first().await?.expect("the user"))
}

/// A page for signed-in users, asked for with the cookie as the browser sends it.
async fn visit(app: &Application, cookie: &Value) -> TestResponse {
    let cookie = cookie.as_str().expect("a cookie").replace('=', "%3D");

    app.get("/settings/password")
        .header("Cookie", format!("{LEGACY_REMEMBER_COOKIE}={cookie}"))
        .await
}

fn assert_signs_in(response: &TestResponse, scenario: &Value) {
    let signs_in = scenario["signs_in"].as_bool().expect("the recorded answer");

    assert_eq!(response.status() == 200, signs_in, "{}", scenario["made"]);
    assert_eq!(response.cookie(RUST_COOKIE).is_some(), signs_in, "{}", scenario["made"]);
}

#[laravel::test(app = with_recorded_key)]
async fn the_cookie_signs_in_whom_was_recorded(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    assert_eq!(fixture["name"], LEGACY_REMEMBER_COOKIE);

    remembered_user(&fixture["inserts"]).await?;
    for scenario in fixture["cookies"].as_array().expect("cookies") {
        assert_signs_in(&visit(&app, &scenario["cookie"]).await, scenario);
    }

    let whole = &fixture["cookies"][0]["cookie"];
    for scenario in fixture["changes"].as_array().expect("changes") {
        remembered_user(&scenario["inserts"]).await?;
        assert_signs_in(&visit(&app, whole).await, scenario);
    }

    Ok(())
}

#[laravel::test(app = with_recorded_key)]
async fn the_cookie_is_traded_for_rusts_own(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let user = remembered_user(&fixture["inserts"]).await?;
    assert!(user.has_enabled_two_factor_authentication());

    let response = visit(&app, &fixture["cookies"][0]["cookie"]).await;
    response
        .assert_ok()
        .assert_authenticated_as(&user)
        .assert_cookie_expired(LEGACY_REMEMBER_COOKIE);
    let signed_in = User::find(user.id).await?.expect("the user");
    assert!(signed_in.last_logged_in_at.is_some());
    assert_eq!(signed_in.remember_token, user.remember_token);

    let remembered = response.cookie(RUST_COOKIE).expect("the app's own cookie");
    app.get("/settings/password")
        .cookie(RUST_COOKIE, &remembered)
        .await
        .assert_ok()
        .assert_authenticated_as(&user);

    Ok(())
}

#[laravel::test(app = with_recorded_key)]
async fn the_cookie_never_replaces_a_signed_in_user(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    remembered_user(&fixture["inserts"]).await?;
    let user = User::factory().create().await?;
    let cookie = fixture["cookies"][0]["cookie"].as_str().expect("a cookie");

    app.get("/settings/password")
        .acting_as(&user)
        .header(
            "Cookie",
            format!("{LEGACY_REMEMBER_COOKIE}={}", cookie.replace('=', "%3D")),
        )
        .await
        .assert_ok()
        .assert_cookie_expired(LEGACY_REMEMBER_COOKIE)
        .assert_inertia()
        .equals("auth.user.id", json!(user.id));

    Ok(())
}
