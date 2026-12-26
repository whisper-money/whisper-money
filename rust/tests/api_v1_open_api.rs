//! `GET /api/v1/openapi.json`: what `tests/Feature/Api/V1/OpenApiSpecTest.php` can't check against
//! this app.

use laravel::testing::prelude::*;

/// The spec is served without a token, to any origin, cacheable, with every URL on the app's own
/// address and no `{{APP_URL}}` placeholder left; a `HEAD` counts like a `GET` (a preflight does
/// not), and a token-less burst is cut at 60 a minute per IP address.
#[laravel::test]
async fn the_spec_is_public_cacheable_and_on_the_app_url(app: Application) -> laravel::Result<()> {
    let app_url = app::http::app_url("").await?;
    let response = app.get("/api/v1/openapi.json").await;
    response
        .assert_ok()
        .assert_header("cache-control", "max-age=3600, public")
        .assert_header("content-type", "application/json")
        .assert_header("x-ratelimit-limit", "60")
        .assert_header("x-ratelimit-remaining", "59");

    let body = response.text();
    assert!(!body.contains("{{APP_URL}}"));
    assert!(body.starts_with("{\n    \"openapi\": \"3.1.2\","));
    let spec: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(spec["servers"][0]["url"], format!("{app_url}/api/v1"));
    assert_eq!(
        spec["components"]["securitySchemes"]["oauth2"]["flows"]["authorizationCode"]["tokenUrl"],
        format!("{app_url}/oauth/token")
    );

    assert_eq!(
        spec["security"],
        json!([{ "personalAccessToken": [] }, { "oauth2": ["api:use"] }])
    );
    let schemes = &spec["components"]["securitySchemes"];
    assert_eq!(schemes["personalAccessToken"]["type"], "http");
    assert_eq!(schemes["personalAccessToken"]["scheme"], "bearer");
    let flow = &schemes["oauth2"]["flows"]["authorizationCode"];
    assert_eq!(flow["authorizationUrl"], format!("{app_url}/oauth/authorize"));
    assert_eq!(flow["scopes"], json!({ "api:use": "Use the Whisper Money API" }));

    let spaces = &spec["paths"]["/spaces"]["get"];
    let keys = |object: &serde_json::Value| -> Vec<String> {
        object.as_object().expect("an object").keys().cloned().collect()
    };
    assert_eq!(spaces["x-token-ability"], "api:read");
    assert_eq!(spaces["tags"], json!(["Spaces"]));
    assert_eq!(keys(&spaces["responses"]), ["200", "401", "403", "429"]);
    assert_eq!(
        spaces["responses"]["401"],
        json!({ "$ref": "#/components/responses/Unauthenticated" })
    );
    let listed = &spaces["responses"]["200"];
    assert_eq!(keys(&listed["headers"]), ["X-RateLimit-Limit", "X-RateLimit-Remaining"]);
    assert_eq!(
        listed["content"]["application/json"]["schema"]["properties"]["data"]["items"],
        json!({ "$ref": "#/components/schemas/Space" })
    );

    app.request(laravel::http::Method::OPTIONS, "/api/v1/openapi.json")
        .header("origin", "https://example.com")
        .header("access-control-request-method", "GET")
        .await
        .assert_status(204)
        .assert_header("access-control-allow-origin", "*");
    app.request(laravel::http::Method::HEAD, "/api/v1/openapi.json")
        .header("origin", "https://example.com")
        .await
        .assert_ok()
        .assert_header("access-control-allow-origin", "*")
        .assert_header("cache-control", "max-age=3600, public");

    for _ in 2..60 {
        app.get("/api/v1/openapi.json").await.assert_ok();
    }
    app.get("/api/v1/openapi.json")
        .await
        .assert_status(429)
        .assert_header("x-ratelimit-remaining", "0");

    Ok(())
}
