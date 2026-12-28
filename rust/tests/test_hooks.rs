#![cfg(feature = "test-hooks")]

use app::models::User;
use laravel::mail::{self, Message};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::{cache, db};

/// The application as the server builds it, for the hooks that move its clock.
fn app_with_clock() -> Application {
    app::build(app::testing::configure()).expect("the application starts")
}

#[laravel::test]
async fn health_reports_the_application_time(app: Application) {
    app.get("/_test/health")
        .await
        .assert_ok()
        .assert_json_path("status", "ok")
        .assert_json_path("user_id", json!(null));
}

#[laravel::test(app = app_with_clock)]
async fn the_clock_freezes_and_runs_again(app: Application) {
    app.post("/_test/clock")
        .json(json!({ "now": "2030-01-02T03:04:05+00:00" }))
        .await
        .assert_ok()
        .assert_json(json!({ "now": "2030-01-02T03:04:05.000000+00:00", "frozen": true }));

    app.get("/_test/health")
        .await
        .assert_json_path("now", "2030-01-02T03:04:05.000000+00:00");

    let response = app.post("/_test/clock").json(json!({ "now": null })).await;
    response.assert_ok().assert_json_path("frozen", false);
    assert!(
        response.json()["now"]
            .as_str()
            .is_some_and(|now| !now.starts_with("2030"))
    );
}

#[laravel::test]
async fn the_clock_rejects_a_time_it_cannot_read(app: Application) {
    app.post("/_test/clock")
        .json(json!({ "now": "yesterday" }))
        .await
        .assert_unprocessable();
}

#[laravel::test]
async fn login_as_logs_an_existing_user_in(app: Application) -> laravel::Result<()> {
    let user = insert_user().await?;
    let id = user.id;

    let response = app.post("/_test/login-as").json(json!({ "user_id": id })).await;
    response
        .assert_ok()
        .assert_json(json!({ "user_id": id }))
        .assert_authenticated_as(&user);

    app.get("/_test/health")
        .with_cookies_from(&response)
        .await
        .assert_json_path("user_id", id.to_string());

    Ok(())
}

#[laravel::test]
async fn login_as_reports_a_user_that_does_not_exist(app: Application) {
    let id: Uuid = laravel::str::uuid();

    app.post("/_test/login-as")
        .json(json!({ "user_id": id }))
        .await
        .assert_not_found()
        .assert_guest();
}

#[laravel::test]
async fn login_as_requires_a_uuid(app: Application) {
    app.post("/_test/login-as")
        .json(json!({ "user_id": 42 }))
        .await
        .assert_unprocessable();
}

#[laravel::test(app = app_with_clock)]
async fn the_hooks_accept_requests_without_a_csrf_token(app: Application) {
    // Test requests say they're same-origin, which passes the CSRF check: say otherwise.
    app.post("/_test/clock")
        .header("sec-fetch-site", "cross-site")
        .json(json!({ "now": null }))
        .await
        .assert_ok();
}

#[test]
fn the_hooks_refuse_to_run_outside_local_and_testing() {
    for environment in ["production", "staging"] {
        let error = app::build(app::testing::configure().with_env("APP_ENV", environment))
            .expect_err("the hooks must not start");

        assert!(error.to_string().contains(environment), "{error}");
    }
}

#[laravel::test(app = app_with_clock)]
async fn reset_starts_a_test_from_a_clean_slate(app: Application) -> laravel::Result<()> {
    app.post("/_test/clock")
        .json(json!({ "now": "2030-01-02T03:04:05+00:00" }))
        .await
        .assert_ok();
    app.post("/_test/config")
        .json(json!({ "app.name": "Changed" }))
        .await
        .assert_ok();
    app.post("/_test/fake")
        .json(json!({ "kinds": ["mail"] }))
        .await
        .assert_ok();
    cache::put("throttle:login", 5, 10.minutes()).await?;

    app.post("/_test/reset").await.assert_ok();

    assert!(!cache::has("throttle:login").await?);
    assert_ne!(app.config().app.name, "Changed");
    app.get("/privacy")
        .await
        .assert_inertia()
        .equals("name", app.config().app.name.as_str());
    app.get("/_test/captured/mail").await.assert_status(409);
    app.get("/_test/health")
        .await
        .assert_json_path_where("now", |now: String| !now.starts_with("2030"));

    Ok(())
}

#[laravel::test]
async fn session_puts_each_key_whole_and_takes_out_a_null(app: Application) {
    app.post("/_test/session")
        .json(json!({ "auth": { "password_confirmed_at": 1_700_000_000 }, "steps": ["connect", "plan"] }))
        .await
        .assert_ok()
        .assert_session_has("auth.password_confirmed_at", json!(1_700_000_000))
        .assert_session_has("steps", json!(["connect", "plan"]));

    app.post("/_test/session")
        .json(json!({ "steps": null }))
        .await
        .assert_ok()
        .assert_session_missing("steps");
}

#[laravel::test(app = app_with_clock)]
async fn rate_limits_set_what_was_counted_and_take_out_what_was_cleared(app: Application) -> laravel::Result<()> {
    app.post("/_test/clock")
        .json(json!({ "now": "2030-01-02T03:04:05+00:00" }))
        .await
        .assert_ok();
    let window_ends = 1_893_553_445 + 60;

    app.post("/_test/rate-limits")
        .json(json!({ "limits": [{ "key": "login-key", "hits": 5, "available_at": window_ends }] }))
        .await
        .assert_ok();
    assert_eq!(cache::get::<i64>("login-key").await?, Some(5));
    assert_eq!(cache::get::<i64>("login-key:timer").await?, Some(window_ends));

    app.post("/_test/rate-limits")
        .json(json!({ "limits": [{ "key": "login-key", "hits": 0, "available_at": 0 }] }))
        .await
        .assert_ok();
    assert!(!cache::has("login-key").await?);
    assert!(!cache::has("login-key:timer").await?);

    Ok(())
}

#[laravel::test]
async fn pages_mounts_a_page_of_the_test_behind_a_login(app: Application) -> laravel::Result<()> {
    let user = insert_user().await?;
    app.get("/testing/user-widgets").await.assert_redirect();

    app.post("/_test/pages")
        .json(json!({ "name": "user-widgets", "props": { "widgets": [{ "id": "a" }] } }))
        .await
        .assert_ok();
    app.get("/testing/user-widgets")
        .acting_as(&user)
        .await
        .assert_header_missing("x-parity-route")
        .assert_inertia()
        .component("testing/user-widgets")
        .equals("widgets", json!([{ "id": "a" }]));
    app.get("/testing/other").acting_as(&user).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn config_overrides_the_keys_the_rust_code_reads(app: Application) {
    app.post("/_test/config")
        .json(json!({ "app.name": "Parity", "mail.mailers.ses.transport": "log" }))
        .await
        .assert_ok()
        .assert_json(json!({ "applied": ["app.name"], "ignored": ["mail.mailers.ses.transport"] }));

    app.get("/privacy").await.assert_inertia().equals("name", "Parity");
}

#[laravel::test]
async fn fakes_record_what_the_application_sends(app: Application) -> laravel::Result<()> {
    let user = insert_user().await?;
    let login = app.post("/_test/login-as").json(json!({ "user_id": user.id })).await;

    app.post("/_test/fake")
        .json(json!({ "kinds": ["mail", "notifications", "jobs", "events"] }))
        .await
        .assert_ok();
    app.post("/_test/probe")
        .with_cookies_from(&login)
        .json(json!({}))
        .await
        .assert_ok();

    app.get("/_test/captured/mail").await.assert_json_path(
        "records",
        json!([{
            "class": "Tests\\Support\\Parity\\Probe\\ProbeMail",
            "to": ["probe@example.com"],
            "cc": [],
            "bcc": [],
            "subject": "Parity probe",
            "queue": null,
            "payload": { "number": 42 },
        }]),
    );
    app.get("/_test/captured/notifications").await.assert_json_path(
        "records",
        json!([{
            "class": "Tests\\Support\\Parity\\Probe\\ProbeNotification",
            "to": ["parity@example.com"],
            "channels": ["mail"],
            "queued": false,
            "payload": { "number": 42 },
        }]),
    );
    app.get("/_test/captured/jobs")
        .await
        .assert_json_count_at("records", 1)
        .assert_json_path("records.0.class", "Tests\\Support\\Parity\\Probe\\ProbeJob")
        .assert_json_path("records.0.payload", json!({ "number": 42 }));
    app.get("/_test/captured/events")
        .await
        .assert_json(json!({ "unrecognized": 0, "records": [{
        "class": "Tests\\Support\\Parity\\Probe\\ProbeEvent",
        "payload": { "number": 42 },
    }] }));

    Ok(())
}

#[laravel::test]
async fn captured_lists_the_guards_logins_under_the_laravel_events(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    app.post("/_test/fake")
        .json(json!({ "kinds": ["events"] }))
        .await
        .assert_ok();
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect();

    app.get("/_test/captured/events")
        .await
        .assert_json_path("unrecognized", 0)
        .assert_json_count_at("records", 1)
        .assert_json_path("records.0.class", "Illuminate\\Auth\\Events\\Login")
        .assert_json_path("records.0.payload.user.id", json!(user.id))
        .assert_json_path("records.0.payload.remember", false);

    Ok(())
}

#[laravel::test]
async fn captured_needs_a_kind_the_test_faked(app: Application) {
    app.get("/_test/captured/sms").await.assert_not_found();
    app.get("/_test/captured/jobs").await.assert_status(409);
}

#[laravel::test]
async fn faking_a_kind_again_starts_it_over(app: Application) {
    app.post("/_test/fake")
        .json(json!({ "kinds": ["events"] }))
        .await
        .assert_ok();
    app.post("/_test/probe").json(json!({})).await.assert_ok();
    app.get("/_test/captured/events")
        .await
        .assert_json_count_at("records", 1);

    app.post("/_test/fake")
        .json(json!({ "kinds": ["events"] }))
        .await
        .assert_ok();

    app.get("/_test/captured/events")
        .await
        .assert_json_count_at("records", 0);
}

#[laravel::test]
async fn captured_counts_what_it_cannot_name(app: Application) -> laravel::Result<()> {
    app.post("/_test/fake")
        .json(json!({ "kinds": ["mail"] }))
        .await
        .assert_ok();
    app.post("/_test/probe").json(json!({})).await.assert_ok();

    mail::to("someone@example.com")
        .send(Message::new().subject("Not ported"))
        .await?;

    app.get("/_test/captured/mail")
        .await
        .assert_json_count_at("records", 1)
        .assert_json_path("unrecognized", 1);

    Ok(())
}

#[laravel::test]
async fn http_stubs_answer_outbound_requests(app: Application) {
    app.post("/_test/http-stubs")
        .json(json!({ "stubs": [{
            "url": "api.example.com/*",
            "responses": [{ "status": 201, "body": "{\"ok\":true}", "headers": { "X-Stub": "yes" } }],
        }] }))
        .await
        .assert_ok()
        .assert_json(json!({ "stubs": 1 }));

    app.post("/_test/probe")
        .json(json!({ "url": "https://api.example.com/users?page=2" }))
        .await
        .assert_json_path("outbound", json!({ "status": 201, "body": "{\"ok\":true}" }));

    app.get("/_test/http-requests")
        .await
        .assert_json_count(1)
        .assert_json_path("0.method", "GET")
        .assert_json_path("0.url", "https://api.example.com/users?page=2");
}

#[laravel::test]
async fn http_stubs_answer_with_a_sequence(app: Application) {
    app.post("/_test/http-stubs")
        .json(json!({ "stubs": [{
            "url": "*",
            "sequence": true,
            "responses": [{ "status": 500 }, { "body": "second" }],
            "when_empty": { "status": 404 },
        }] }))
        .await
        .assert_ok();

    for status in [500, 200, 404] {
        app.post("/_test/probe")
            .json(json!({ "url": "https://example.com" }))
            .await
            .assert_json_path("outbound.status", status);
    }
}

#[laravel::test]
async fn new_http_stubs_keep_the_requests_sent_before(app: Application) {
    for body in ["first", "second"] {
        app.post("/_test/http-stubs")
            .json(json!({ "stubs": [{ "url": "*", "responses": [{ "body": body }] }] }))
            .await
            .assert_ok();
        app.post("/_test/probe")
            .json(json!({ "url": format!("https://example.com/{body}") }))
            .await
            .assert_json_path("outbound.body", body);
    }

    app.get("/_test/http-requests")
        .await
        .assert_json_count(2)
        .assert_json_path("1.url", "https://example.com/second");
}

#[laravel::test]
async fn http_stubs_can_refuse_stray_requests(app: Application) {
    app.post("/_test/http-stubs")
        .json(json!({
            "stubs": [{ "url": "api.example.com/*", "responses": [{ "body": "stubbed" }] }],
            "prevent_stray_requests": true,
        }))
        .await
        .assert_ok();

    app.post("/_test/probe")
        .json(json!({ "url": "https://api.example.com/ok" }))
        .await
        .assert_json_path("outbound.body", "stubbed");
    app.post("/_test/probe")
        .json(json!({ "url": "https://elsewhere.example.com" }))
        .await
        .assert_server_error();
}

#[laravel::test]
async fn a_response_from_an_app_route_names_the_route(app: Application) {
    app.get("/privacy")
        .await
        .assert_ok()
        .assert_header("x-parity-route", "GET /privacy");
}

#[laravel::test]
async fn a_response_from_the_fallback_or_no_route_is_not_marked(app: Application) {
    app.get("/no-such-page")
        .await
        .assert_not_found()
        .assert_header_missing("x-parity-route");
    app.post("/privacy").await.assert_header_missing("x-parity-route");
}

#[laravel::test(app = app_with_clock)]
async fn a_response_from_a_test_hook_is_not_marked(app: Application) {
    app.get("/_test/health")
        .await
        .assert_ok()
        .assert_header_missing("x-parity-route");
    app.post("/_test/reset")
        .await
        .assert_ok()
        .assert_header_missing("x-parity-route")
        .assert_json_path("health_check", app::HEALTH_CHECK);
}

#[laravel::test]
async fn sql_seeds_and_reads_the_database(app: Application) {
    app.post("/_test/sql")
        .json(json!({
            "execute": "INSERT INTO banks (id, name) VALUES (UUID(), 'First Bank'); INSERT INTO banks (id, name) VALUES (UUID(), 'Second Bank')",
            "select": "SELECT name, logo, 7 AS seven FROM banks ORDER BY name",
        }))
        .await
        .assert_ok()
        .assert_json(json!({ "rows": [
            { "name": "First Bank", "logo": null, "seven": 7 },
            { "name": "Second Bank", "logo": null, "seven": 7 },
        ] }));
}

async fn insert_user() -> laravel::Result<User> {
    let id = laravel::str::uuid();
    db::query!(
        "INSERT INTO users (id, name, email, password, created_at, updated_at)
        VALUES ({id}, 'Parity', 'parity@example.com', 'not-a-hash', NOW(), NOW())"
    )
    .insert()
    .await?;

    Ok(User::find(id).await?.expect("the user was just inserted"))
}
