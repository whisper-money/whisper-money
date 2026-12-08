#![cfg(feature = "test-hooks")]

use app::models::User;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn health_reports_the_application_time(app: Application) {
    app.get("/_test/health")
        .await
        .assert_ok()
        .assert_json_path("status", "ok")
        .assert_json_path("user_id", json!(null));
}

#[laravel::test]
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
    let id = laravel::str::uuid();
    db::query!(
        "INSERT INTO users (id, name, email, password, created_at, updated_at)
        VALUES ({id}, 'Parity', 'parity@example.com', 'not-a-hash', NOW(), NOW())"
    )
    .insert()
    .await?;
    let user = User::find(id).await?.expect("the user was just inserted");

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

#[laravel::test]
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
