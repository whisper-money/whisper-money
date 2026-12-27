//! Settings → API and Settings → AI Connector: each screen manages only its own surface's personal
//! access tokens and connected OAuth apps. Ports the in-process tests of
//! `tests/Feature/Settings/{ApiToken,McpToken}Test.php`; the connected apps are seeded here, where
//! `ConnectedAppsTest.php` connects them through the OAuth server Rust doesn't serve yet.

use crate::support::fail_queries;
use app::models::{ApiRequest, PersonalAccessToken, User};
use laravel::db::{self, col, values};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};

fn abilities(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

async fn token(user: &User, names: &[&str]) -> laravel::Result<PersonalAccessToken> {
    Ok(PersonalAccessToken::issue(user, "Other", abilities(names), None)
        .await?
        .0)
}

async fn still_there(token: &PersonalAccessToken) -> laravel::Result<bool> {
    Ok(PersonalAccessToken::find(token.id).await?.is_some())
}

#[laravel::test]
async fn cannot_rotate_or_revoke_an_mcp_or_wildcard_token_from_the_api_screen(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for names in [&["mcp:read", "mcp:write"][..], &["*"]] {
        let token = token(&user, names).await?;

        app.post(format!("/settings/api/tokens/{}/rotate", token.id))
            .acting_as(&user)
            .form([("password", "password")])
            .await
            .assert_not_found();
        app.delete(format!("/settings/api/tokens/{}", token.id))
            .acting_as(&user)
            .await
            .assert_not_found();

        assert!(still_there(&token).await?);
    }

    Ok(())
}

#[laravel::test]
async fn cannot_rotate_or_revoke_an_api_token_from_the_mcp_screen(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let token = token(&user, &["api:read"]).await?;

    app.post(format!("/settings/mcp/tokens/{}/rotate", token.id))
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_not_found();
    app.delete(format!("/settings/mcp/tokens/{}", token.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    assert!(still_there(&token).await?);

    Ok(())
}

#[laravel::test]
async fn cannot_rotate_or_revoke_another_users_token(app: Application) -> laravel::Result<()> {
    let other = User::factory().create().await?;
    let token = token(&other, &["api:read"]).await?;
    let user = User::factory().create().await?;

    app.post(format!("/settings/api/tokens/{}/rotate", token.id))
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_forbidden();
    app.delete(format!("/settings/api/tokens/{}", token.id))
        .acting_as(&user)
        .await
        .assert_forbidden();

    assert!(still_there(&token).await?);

    Ok(())
}

#[laravel::test]
async fn an_api_token_is_flashed_once_and_rotates_with_its_lifetime(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let response = app
        .post("/settings/api/tokens")
        .acting_as(&user)
        .form([
            ("password", "password"),
            ("name", "Script"),
            ("scope", "read_write"),
            ("expiry", "30_days"),
        ])
        .await;
    response.assert_redirect_to("/settings/api");
    let plain = response
        .session("api_token")
        .and_then(Value::as_str)
        .unwrap()
        .to_owned();
    assert!(plain.starts_with("wm_api_"));

    let created = PersonalAccessToken::find_token(&plain).await?.unwrap();
    assert_eq!(created.ability_list(), abilities(&["api:read", "api:write"]));
    let lifetime = created.expires_at.unwrap().as_second() - created.created_at.unwrap().as_second();
    assert_eq!(lifetime, 30 * 86_400);

    app.post(format!("/settings/api/tokens/{}/rotate", created.id))
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_redirect_to("/settings/api");

    let fresh = PersonalAccessToken::query().get().await?;
    assert_eq!(fresh.len(), 1);
    assert_ne!(fresh[0].id, created.id);
    assert_eq!(
        (fresh[0].name.as_str(), fresh[0].ability_list()),
        ("Script", created.ability_list())
    );
    let renewed = fresh[0].expires_at.unwrap().as_second() - laravel::now().timestamp().as_second();
    // MySQL rounds the stored second, so the renewed expiry may land one second past `now`.
    assert!((30 * 86_400 - 5..=30 * 86_400 + 1).contains(&renewed), "{renewed}");

    Ok(())
}

#[laravel::test]
async fn an_expired_api_token_cannot_be_rotated_and_a_wrong_password_rotates_nothing(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let (fresh, _) = PersonalAccessToken::issue(&user, "Fresh", abilities(&["api:read"]), None).await?;
    let (expired, _) = PersonalAccessToken::issue(
        &user,
        "Expired",
        abilities(&["api:read"]),
        Some(laravel::now().timestamp() - 1.hours()),
    )
    .await?;

    app.post(format!("/settings/api/tokens/{}/rotate", expired.id))
        .acting_as(&user)
        .from("http://localhost/settings/api")
        .form([("password", "password")])
        .await
        .assert_redirect_to("/settings/api")
        .assert_invalid(&["token"]);
    app.post(format!("/settings/api/tokens/{}/rotate", fresh.id))
        .acting_as(&user)
        .from("http://localhost/settings/api")
        .form([("password", "wrong-password")])
        .await
        .assert_invalid(&["password"]);

    assert!(still_there(&expired).await? && still_there(&fresh).await?);
    assert_eq!(PersonalAccessToken::query().count().await?, 2);

    Ok(())
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// Creating and rotating an API token need the paid plan; revoking one never does.
#[laravel::test(app = app_with_subscriptions)]
async fn a_free_user_can_revoke_an_api_token_but_not_create_or_rotate_one(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let owned = token(&user, &["api:read"]).await?;

    app.post("/settings/api/tokens")
        .acting_as(&user)
        .form([("password", "password"), ("name", "Script"), ("scope", "read")])
        .await
        .assert_forbidden();
    app.post(format!("/settings/api/tokens/{}/rotate", owned.id))
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_forbidden();
    assert!(still_there(&owned).await?);

    app.delete(format!("/settings/api/tokens/{}", owned.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/api");
    assert!(!still_there(&owned).await?);

    Ok(())
}

#[laravel::test]
async fn the_mcp_screen_lists_mcp_and_wildcard_tokens_never_api_ones(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    PersonalAccessToken::issue(&user, "MCP", abilities(&["mcp:read"]), None).await?;
    PersonalAccessToken::issue(&user, "API", abilities(&["api:read"]), None).await?;
    PersonalAccessToken::issue(&user, "Wildcard", abilities(&["*"]), None).await?;

    app.get("/settings/mcp")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("settings/mcp")
        .satisfies("tokens", |tokens: Vec<Value>| {
            let mut listed: Vec<(String, String)> = tokens
                .iter()
                .map(|token| {
                    (
                        token["name"].as_str().unwrap().to_owned(),
                        token["scope"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            listed.sort();

            listed
                == [
                    ("MCP".to_owned(), "read".to_owned()),
                    ("Wildcard".to_owned(), "read_write".to_owned()),
                ]
        });

    Ok(())
}

/// A client with a live access token (and refresh token) for the user, as connecting it leaves.
async fn connect(user: &User, client_id: &str, redirect: &str, scope: &str) -> laravel::Result<String> {
    let now = laravel::now().timestamp();
    if db::table("oauth_clients")
        .filter(col("id").eq(client_id))
        .count()
        .await?
        == 0
    {
        db::table("oauth_clients")
            .insert(values! {
                id: client_id,
                name: "Some app",
                redirect_uris: json!([redirect]).to_string(),
                grant_types: json!(["authorization_code", "refresh_token"]).to_string(),
                revoked: false,
                created_at: now,
                updated_at: now,
            })
            .await?;
    }
    let token_id = laravel::str::random(80);
    db::table("oauth_access_tokens")
        .insert(values! {
            id: &token_id,
            user_id: user.id,
            client_id: client_id,
            scopes: json!([scope]).to_string(),
            revoked: false,
            created_at: now,
            updated_at: now,
            expires_at: now + 1.hour(),
        })
        .await?;
    db::table("oauth_refresh_tokens")
        .insert(values! {
            id: laravel::str::random(80),
            access_token_id: &token_id,
            revoked: false,
            expires_at: now + 720.hours(),
        })
        .await?;

    Ok(token_id)
}

async fn revoked(token_id: &str) -> laravel::Result<bool> {
    Ok(db::table("oauth_access_tokens")
        .filter(col("id").eq(token_id) & col("revoked").eq(true))
        .count()
        .await?
        == 1)
}

#[laravel::test]
async fn each_screen_lists_and_disconnects_only_the_apps_of_its_scope(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let client = "9c6f4a7e-0000-4000-8000-000000000001";
    let api_token = connect(&user, client, "https://claude.ai/api/mcp/auth_callback", "api:use").await?;
    let mcp_token = connect(&user, client, "https://claude.ai/api/mcp/auth_callback", "mcp:use").await?;
    let others = connect(
        &User::factory().create().await?,
        "9c6f4a7e-0000-4000-8000-000000000002",
        "https://budget-sync.test/callback",
        "api:use",
    )
    .await?;
    create!(ApiRequest::factory().oauth(client) { user_id: user.id }).await?;

    app.get("/settings/api")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("connectedApps", 1)
        .equals("connectedApps.0.id", client)
        .equals("connectedApps.0.name", "Claude")
        .equals("connectedApps.0.verified", true)
        .equals("connectedApps.0.redirect", "https://claude.ai")
        .equals("connectedApps.0.scopes", json!(["API"]))
        .satisfies("connectedApps.0.last_used_at", |at: Option<String>| at.is_some());
    app.get("/settings/mcp")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("connectedApps", 1)
        .equals("connectedApps.0.scopes", json!(["AI Connector"]))
        .equals("connectedApps.0.last_used_at", Value::Null);

    app.delete(format!("/settings/api/apps/{client}"))
        .acting_as(&user)
        .await
        .assert_redirect();
    app.delete("/settings/api/apps/9c6f4a7e-0000-4000-8000-000000000002")
        .acting_as(&user)
        .await
        .assert_redirect();

    assert!(revoked(&api_token).await?);
    assert!(!revoked(&mcp_token).await?);
    assert!(!revoked(&others).await?);
    assert_eq!(
        db::table("oauth_refresh_tokens")
            .filter(col("access_token_id").eq(&api_token) & col("revoked").eq(true))
            .count()
            .await?,
        1
    );
    app.get("/settings/api")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("connectedApps", 0);

    Ok(())
}

/// PHP binds the route's token before `block-demo` and `block-shared` refuse the shared accounts:
/// a token that doesn't exist is a `404` for them too, and an existing one is refused.
#[laravel::test]
async fn a_shared_account_gets_a_404_for_a_missing_token_before_being_refused(app: Application) -> laravel::Result<()> {
    let demo = User::factory().create().email("demo@whisper.money").await?;
    let owned = token(&demo, &["mcp:use"]).await?;

    app.delete("/settings/mcp/tokens/999999")
        .acting_as(&demo)
        .await
        .assert_not_found();
    app.delete(format!("/settings/mcp/tokens/{}", owned.id))
        .acting_as(&demo)
        .from("http://localhost/settings/mcp")
        .await
        .assert_redirect_to("/settings/mcp");
    assert!(still_there(&owned).await?);

    Ok(())
}

#[laravel::test]
async fn keeps_only_the_old_token_when_rotating_it_fails_halfway(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let token = token(&user, &["api:read"]).await?;
    fail_queries(|sql| sql.starts_with("delete from `personal_access_tokens`"));

    app.post(format!("/settings/api/tokens/{}/rotate", token.id))
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_internal_server_error();

    let kept: Vec<PersonalAccessToken> = PersonalAccessToken::query().get().await?;
    assert_eq!(kept.iter().map(|kept| kept.id).collect::<Vec<_>>(), [token.id]);

    Ok(())
}
