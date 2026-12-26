//! What the cross-check with PHP (`oauth_server_parity.rs`) doesn't reach of the OAuth server: a
//! forced sign-in, what is reported and what isn't offered.

use app::models::User;
use app::support::crypt::encrypt_serialized;
use laravel::db::{self, values};
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

use crate::support::logs::Logs;

const CLIENT: &str = "0193c2a1-5f10-7c3e-9b1a-3d1f0f6f2a10";
const CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";

async fn public_client() -> laravel::Result<()> {
    db::table("oauth_clients")
        .insert(values! {
            id: CLIENT,
            name: "Claude",
            redirect_uris: json!([CALLBACK]).to_string(),
            grant_types: json!(["authorization_code", "refresh_token"]).to_string(),
            revoked: false,
        })
        .await?;

    Ok(())
}

fn authorize_url(extra: &str) -> String {
    let challenge = "a".repeat(43);

    format!(
        "/oauth/authorize?response_type=code&client_id={CLIENT}&code_challenge={challenge}&code_challenge_method=S256{extra}"
    )
}

fn keyless() -> Application {
    app::testing::configure()
        .with_env("PASSPORT_PRIVATE_KEY", "not a key")
        .create()
}

#[laravel::test(app = app::testing::create)]
async fn an_app_that_asks_for_a_new_sign_in_gets_it_once(app: Application) -> laravel::Result<()> {
    public_client().await?;
    let user = User::factory().create().await?;
    let url = authorize_url("&prompt=login");

    let turned_away = app.get(&url).acting_as(&user).cookie("laravel_token", "a token").await;
    turned_away
        .assert_redirect_to("/login")
        .assert_guest()
        .assert_cookie_expired("laravel_token");

    app.get(&url)
        .acting_as(&user)
        .with_cookies_from(&turned_away)
        .await
        .assert_ok()
        .assert_see("Connect Claude to");

    Ok(())
}

#[laravel::test(app = keyless)]
async fn only_what_breaks_is_reported(app: Application) -> laravel::Result<()> {
    let logs = Logs::capture();
    app.get("/oauth/authorize").await.assert_status(400);
    app.post("/oauth/token")
        .form(json!({ "grant_type": "refresh_token", "client_id": CLIENT }))
        .await
        .assert_status(401);
    assert!(logs.reported().is_empty());

    let secret = laravel::hash::make("secret").await?;
    db::table("oauth_clients")
        .insert(values! {
            id: CLIENT,
            name: "Robot",
            secret: secret,
            redirect_uris: "[]",
            grant_types: json!(["client_credentials"]).to_string(),
            revoked: false,
            created_at: laravel::now().timestamp() - 1.hours(),
        })
        .await?;
    app.post("/oauth/token")
        .form(json!({ "grant_type": "client_credentials", "client_id": CLIENT, "client_secret": "secret" }))
        .await
        .assert_status(500);
    assert_eq!(logs.reported().len(), 1);

    Ok(())
}

#[laravel::test(app = app::testing::create)]
async fn the_device_flow_is_not_offered(app: Application) {
    for path in ["/oauth/device", "/oauth/device/authorize"] {
        app.get(path).await.assert_status(404);
    }
    app.post("/oauth/device/code").await.assert_status(404);
}

/// Where a guest was heading when the login form stopped them.
fn heading_to_the_consent_screen() -> serde_json::Value {
    json!({ "url": { "intended": INTENDED } })
}

const INTENDED: &str = "http://localhost/oauth/authorize?client_id=chatgpt&state=abc";

#[laravel::test(app = app::testing::create)]
async fn logging_in_to_finish_an_authorization_leaves_inertia_with_a_full_page_visit(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    let credentials = [("email", user.email.as_str()), ("password", "password")];

    // A plain redirect would be followed by the login form's XHR, and the browser blocks the
    // cross-origin hop to the client that comes after it.
    app.post("/login")
        .with_session(heading_to_the_consent_screen())
        .header("X-Inertia", "true")
        .form(credentials)
        .await
        .assert_status(409)
        .assert_header("X-Inertia-Location", INTENDED)
        .assert_authenticated_as(&user);

    app.post("/login")
        .with_session(heading_to_the_consent_screen())
        .form(credentials)
        .await
        .assert_redirect_to(INTENDED);

    Ok(())
}

#[laravel::test(app = app::testing::create)]
async fn passing_the_two_factor_challenge_to_finish_an_authorization_leaves_inertia_with_a_full_page_visit(
    app: Application,
) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    update!(user {
        two_factor_recovery_codes: Some(encrypt_serialized(&json!(["code1", "code2"]).to_string())?),
    })
    .await?;

    let challenge = app
        .post("/login")
        .with_session(heading_to_the_consent_screen())
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    challenge.assert_redirect_to("http://localhost/two-factor-challenge");

    app.post("/two-factor-challenge")
        .with_cookies_from(&challenge)
        .header("X-Inertia", "true")
        .form([("recovery_code", "code1")])
        .await
        .assert_status(409)
        .assert_header("X-Inertia-Location", INTENDED);

    Ok(())
}

fn app_with_plans() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test(app = app_with_plans)]
async fn a_user_who_may_not_approve_never_skips_the_consent_screen(app: Application) -> laravel::Result<()> {
    public_client().await?;
    let user = User::factory().create().await?;
    db::table("oauth_access_tokens")
        .insert(values! {
            id: "a".repeat(80),
            user_id: user.id,
            client_id: CLIENT,
            scopes: json!(["api:use"]).to_string(),
            revoked: false,
            expires_at: laravel::now().timestamp() + 1.hours(),
        })
        .await?;

    app.get(authorize_url("&scope=api:use"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_see("The API is available on a paid plan")
        .assert_dont_see("authorizeForm\"");
    // On the dedicated OAuth host the plans open there too, where the user is signed in.
    app.get(format!("http://oauth.whisper.test{}", authorize_url("&scope=api:use")))
        .acting_as(&user)
        .await
        .assert_see("http://oauth.whisper.test/subscribe");
    app.get(authorize_url("&scope=api:use&prompt=none"))
        .acting_as(&user)
        .await
        .assert_redirect_contains("error=consent_required");

    assert_eq!(db::table("oauth_auth_codes").count().await?, 0);

    Ok(())
}

#[laravel::test(app = app::testing::create)]
async fn a_deleted_account_still_signed_in_elsewhere_is_a_guest(app: Application) -> laravel::Result<()> {
    public_client().await?;
    let mut user = User::factory().create().await?;
    update!(user {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    app.get(authorize_url("&prompt=none"))
        .acting_as(&user)
        .await
        .assert_redirect_contains("error=login_required");

    Ok(())
}

#[laravel::test(app = app::testing::create)]
async fn the_cancel_button_denies_the_app(app: Application) -> laravel::Result<()> {
    public_client().await?;
    let user = User::factory().create().await?;
    let screen = app.get(authorize_url("")).acting_as(&user).await;
    let token = screen
        .text()
        .split_once("name=\"auth_token\" value=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(token, _)| token.to_owned())
        .expect("the screen carries its token");

    // A browser can only post the form, to the address that approves: `_method` makes the difference.
    app.post("/oauth/authorize")
        .acting_as(&user)
        .with_cookies_from(&screen)
        .form([("_method", "DELETE"), ("auth_token", token.as_str())])
        .await
        .assert_redirect_contains("error=access_denied");
    assert_eq!(db::table("oauth_auth_codes").count().await?, 0);

    Ok(())
}
