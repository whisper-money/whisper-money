//! The public API's plumbing: Sanctum-compatible personal access tokens, the `api-v1` middleware
//! group and its error shape.

use app::models::{ApiRequest, PersonalAccessToken, User};
use laravel::http::Method;
use laravel::testing::prelude::*;
use serde_json::json;

fn abilities(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

async fn bearer(user: &User, names: &[&str]) -> laravel::Result<String> {
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities(names), None).await?;

    Ok(format!("Bearer {plain}"))
}

#[laravel::test]
async fn tokens_are_prefixed_by_their_surface_with_a_checksum_and_without_the_id(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for (names, prefix) in [
        (&["api:read"][..], "wm_api_"),
        (&["api:read", "api:write"], "wm_api_"),
        (&["mcp:read"], "wm_mcp_"),
        (&["mcp:read", "mcp:write"], "wm_mcp_"),
        (&["other"], "wm_"),
        (&["*"], "wm_"),
    ] {
        let (token, plain) = PersonalAccessToken::issue(&user, "X", abilities(names), None).await?;
        let rest = plain.strip_prefix(prefix).unwrap();

        assert_eq!(rest.len(), 48, "{plain}");
        assert!(rest[..40].chars().all(|c| c.is_ascii_alphanumeric()));
        assert!(rest[40..].chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert_eq!(format!("{:08x}", crc32fast::hash(&rest.as_bytes()[..40])), &rest[40..]);
        assert!(!plain.contains('|'));
        assert_eq!(PersonalAccessToken::find_token(&plain).await?.unwrap().id, token.id);
    }

    Ok(())
}

#[laravel::test]
async fn a_token_cannot_carry_both_api_and_mcp_abilities(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let refused = PersonalAccessToken::issue(&user, "X", abilities(&["api:read", "mcp:read"]), None).await;

    assert!(refused.is_err());

    Ok(())
}

#[laravel::test]
async fn a_prefixed_token_resolves_by_the_hash_of_the_whole_string(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let (token, plain) = PersonalAccessToken::issue(&user, "X", abilities(&["api:read"]), None).await?;

    assert_eq!(PersonalAccessToken::find_token(&plain).await?.unwrap().id, token.id);
    assert!(PersonalAccessToken::find_token(&format!("{plain}x")).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_legacy_id_and_secret_token_still_resolves(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let (token, _) = PersonalAccessToken::issue(&user, "Legacy", abilities(&["mcp:read"]), None).await?;
    let secret = laravel::str::random(40);
    laravel::db::table("personal_access_tokens")
        .filter(laravel::db::col("id").eq(token.id))
        .update(laravel::db::values! { token: sha256_hex(&secret) })
        .await?;

    let found = PersonalAccessToken::find_token(&format!("{}|{secret}", token.id)).await?;

    assert_eq!(found.unwrap().id, token.id);
    assert!(
        PersonalAccessToken::find_token(&format!("{}|wrong", token.id))
            .await?
            .is_none()
    );
    assert!(
        PersonalAccessToken::find_token(&format!("x{}|{secret}", token.id))
            .await?
            .is_none()
    );

    Ok(())
}

fn sha256_hex(plain: &str) -> String {
    use sha2::Digest;

    hex::encode(sha2::Sha256::digest(plain.as_bytes()))
}

#[laravel::test]
async fn a_read_token_lists_spaces_and_records_the_request(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let token = bearer(&user, &["api:read"]).await?;

    app.get("/api/v1/spaces")
        .header("authorization", &token)
        .await
        .assert_ok()
        .assert_header("x-ratelimit-limit", "60")
        .assert_header("x-ratelimit-remaining", "59")
        .assert_json_path("data.0.personal", json!(true))
        .assert_json_path("data.0.owned", json!(true));

    let recorded = ApiRequest::query().get().await?;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].endpoint, "api.v1.spaces.index");
    assert_eq!(recorded[0].status, 200);

    let token = PersonalAccessToken::query().first().await?.unwrap();
    assert!(token.last_used_at.is_some());

    Ok(())
}

#[laravel::test]
async fn tokens_of_another_surface_and_no_token_are_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/api/v1/spaces")
        .await
        .assert_unauthorized()
        .assert_header("www-authenticate", "Bearer")
        .assert_exact_json(json!({ "message": "Unauthenticated.", "code": "unauthenticated" }));

    for names in [&["mcp:read"][..], &["*"]] {
        let token = bearer(&user, names).await?;

        app.get("/api/v1/spaces")
            .header("authorization", &token)
            .await
            .assert_forbidden()
            .assert_json_path("code", json!("insufficient_scope"));
    }

    assert_eq!(ApiRequest::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn an_expired_token_is_unauthenticated(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let yesterday = laravel::now().timestamp() - laravel::time::ToSpan::hours(24);
    let (_, plain) = PersonalAccessToken::issue(&user, "Old", abilities(&["api:read"]), Some(yesterday)).await?;

    app.get("/api/v1/spaces")
        .header("authorization", format!("Bearer {plain}"))
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn an_unknown_endpoint_answers_the_json_error_shape(app: Application) -> laravel::Result<()> {
    app.get("/api/v1/nope")
        .await
        .assert_not_found()
        .assert_exact_json(json!({ "message": "The route api/v1/nope could not be found.", "code": "not_found" }));

    Ok(())
}

#[laravel::test]
async fn another_method_lists_the_allowed_ones_as_symfony_does(app: Application) -> laravel::Result<()> {
    app.delete("/api/v1/spaces")
        .await
        .assert_status(405)
        .assert_header("allow", "GET, HEAD")
        .assert_exact_json(json!({
            "message": "The DELETE method is not supported for route api/v1/spaces. Supported methods: GET, HEAD.",
            "code": "method_not_allowed",
        }));

    Ok(())
}

#[laravel::test]
async fn a_preflight_is_a_no_content_exposing_the_headers_as_configured(app: Application) -> laravel::Result<()> {
    app.request(Method::OPTIONS, "/api/v1/spaces")
        .header("origin", "https://spa.example")
        .header("access-control-request-method", "POST")
        .await
        .assert_status(204)
        .assert_header("access-control-allow-origin", "*")
        .assert_header("access-control-max-age", "86400")
        .assert_header_missing("access-control-allow-credentials");

    let user = User::factory().create().await?;
    app.get("/api/v1/spaces")
        .header("origin", "https://spa.example")
        .header("authorization", bearer(&user, &["api:read"]).await?)
        .await
        .assert_ok()
        .assert_header(
            "access-control-expose-headers",
            "X-RateLimit-Limit, X-RateLimit-Remaining, X-RateLimit-Reset, Retry-After, Idempotent-Replayed",
        );

    Ok(())
}

#[laravel::test]
async fn a_head_request_is_recorded_as_the_get_endpoint(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.request(Method::HEAD, "/api/v1/spaces")
        .header("authorization", bearer(&user, &["api:read"]).await?)
        .await
        .assert_ok();

    let recorded = ApiRequest::query().first().await?.unwrap();
    assert_eq!(
        (recorded.method.as_str(), recorded.endpoint.as_str()),
        ("HEAD", "api.v1.spaces.index")
    );

    Ok(())
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test(app = app_with_subscriptions)]
async fn a_user_without_the_plan_gets_the_subscribe_link_and_is_still_recorded(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let app_url = app.config().app.url.trim_end_matches('/').to_owned();

    app.get("/api/v1/spaces")
        .header("authorization", bearer(&user, &["api:read"]).await?)
        .await
        .assert_forbidden()
        .assert_exact_json(json!({
            "message": "A paid (Standard) plan is required to use the Whisper Money API.",
            "code": "plan_required",
            "subscribe_url": format!("{app_url}/subscribe"),
        }));

    assert_eq!(ApiRequest::query().first().await?.unwrap().status, 403);

    Ok(())
}

#[laravel::test]
async fn the_shared_demo_account_cannot_use_the_api(app: Application) -> laravel::Result<()> {
    let demo = User::factory().create().email("demo@whisper.money").await?;

    app.get("/api/v1/spaces")
        .header("authorization", bearer(&demo, &["api:read"]).await?)
        .await
        .assert_forbidden()
        .assert_exact_json(json!({
            "message": "The API is not available on a shared account.",
            "code": "shared_account",
        }));

    Ok(())
}

#[cfg(feature = "test-hooks")]
mod with_test_routes {
    use super::*;

    #[laravel::test]
    async fn a_server_error_hides_its_internals(app: Application) -> laravel::Result<()> {
        let user = User::factory().create().await?;
        let token = bearer(&user, &["api:read"]).await?;

        app.get("/api/v1/_test/boom")
            .header("authorization", &token)
            .await
            .assert_internal_server_error()
            .assert_exact_json(json!({ "message": "Internal Server Error", "code": "internal_server_error" }));

        Ok(())
    }

    #[laravel::test]
    async fn a_read_only_token_cannot_write(app: Application) -> laravel::Result<()> {
        let user = User::factory().create().await?;
        let token = bearer(&user, &["api:read"]).await?;

        app.post("/api/v1/_test/echo")
            .header("authorization", &token)
            .await
            .assert_forbidden()
            .assert_exact_json(json!({
                "message": "This token is read-only. Create a read & write token to make changes.",
                "code": "insufficient_scope",
            }));

        Ok(())
    }

    #[laravel::test]
    async fn an_idempotency_key_replays_the_first_response(app: Application) -> laravel::Result<()> {
        let user = User::factory().create().await?;
        let token = bearer(&user, &["api:read", "api:write"]).await?;

        let first = app
            .post("/api/v1/_test/echo")
            .header("authorization", &token)
            .header("idempotency-key", "create-1")
            .json(json!({ "name": "Trips" }))
            .await;
        first.assert_created().assert_header_missing("idempotent-replayed");
        let replay = app
            .post("/api/v1/_test/echo")
            .header("authorization", &token)
            .header("idempotency-key", "create-1")
            .json(json!({ "name": "Trips" }))
            .await;
        replay.assert_created().assert_header("idempotent-replayed", "true");
        assert_eq!(first.text(), replay.text());

        app.post("/api/v1/_test/echo")
            .header("authorization", &token)
            .header("idempotency-key", "create-1")
            .json(json!({ "name": "Holidays" }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["Idempotency-Key"]);

        Ok(())
    }
}

/// `whereUuid`: an id that isn't a UUID matches no route, so it is a `404` before the token is
/// even looked at, and nothing is recorded. A wrong method on such a path is the same `404`.
#[laravel::test]
async fn an_id_that_is_not_a_uuid_matches_no_route(app: Application) -> laravel::Result<()> {
    for method in [Method::GET, Method::PUT] {
        app.request(method, "/api/v1/categories/abc")
            .await
            .assert_not_found()
            .assert_exact_json(json!({
                "message": "The route api/v1/categories/abc could not be found.",
                "code": "not_found",
            }));
    }
    assert_eq!(ApiRequest::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_bare_options_on_a_malformed_id_matches_no_route(app: Application) -> laravel::Result<()> {
    app.request(Method::OPTIONS, "/api/v1/labels/abc")
        .await
        .assert_not_found()
        .assert_json_path("code", json!("not_found"));

    Ok(())
}
