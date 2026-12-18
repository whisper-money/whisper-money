//! `POST /api/import/column-suggestions`: the gate's answer, a suggestion from a faked Jev, and the
//! in-process tests of `tests/Feature/Api/ImportColumnSuggestionTest.php`. No provider is reached.

use app::models::User;
use laravel::cache;
use laravel::http::client::{self as http, FakeHandler};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};
use support::logs::Logs;

mod support;

const JEV: &str = "api.typesafe.ai/*";

fn app_without_typesafe() -> Application {
    app::testing::configure().with_env("TYPESAFE_API_KEY", "").create()
}

fn app_with_typesafe() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
        .create()
}

/// PHP's `ai_import_mapping.report_every_minutes` of 15, pinned rather than left to the default.
fn fifteen_minute_reports() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
        .with_env("AI_IMPORT_MAPPING_REPORT_EVERY_MINUTES", "15")
        .create()
}

/// `bankExportColumns()`.
fn bank_export_columns() -> Value {
    json!([
        { "header": "Fecha operación", "shape": "date (dd/mm/yyyy)" },
        { "header": "Concepto", "shape": "text, avg 24 chars, distinct values" },
        { "header": "Importe", "shape": "number, 2 decimals, mixed signs" },
        { "header": "Saldo", "shape": "number, 2 decimals, all positive" },
    ])
}

#[laravel::test(app = app_without_typesafe)]
async fn column_suggestions_are_refused_without_typesafe(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;

    app.post("/api/import/column-suggestions")
        .acting_as(&user)
        .json(json!({ "kind": "transaction", "columns": [] }))
        .await
        .assert_status(403)
        .assert_json(json!({ "message": "This action is unauthorized." }));

    Ok(())
}

#[laravel::test(app = app_with_typesafe)]
async fn column_suggestions_map_each_field_to_the_column_jev_picked(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    let jev = http::fake().with(
        JEV,
        http::response().json(json!({
            "model": "jev-latest",
            "answers": {
                "transaction_date": { "choice": "0", "confidence": 0.97 },
                "description": { "choice": "1", "confidence": 0.9 },
                "amount": { "choice": "2", "confidence": 0.3 },
                "currency": { "choice": "none", "confidence": 0.92 },
            },
        })),
    );

    let response = app
        .post("/api/import/column-suggestions")
        .acting_as(&user)
        .json(json!({ "kind": "transaction", "columns": bank_export_columns() }))
        .await;

    response.assert_ok();
    let body = response.json();
    assert_eq!(body["cached"], false);
    assert_eq!(
        body["data"]["transaction_date"],
        json!({ "column": "Fecha operación", "index": 0, "confidence": 0.97 })
    );
    assert_eq!(
        body["data"]["amount"],
        json!({ "column": null, "index": null, "confidence": 0.3 })
    );
    assert_eq!(body["data"]["currency"]["index"], Value::Null);
    jev.assert_sent(|request| {
        let sent = request.data();
        sent["questions"]["transaction_date"]["criteria"]["0"] == "Fecha operación"
            && sent["state"]["columns"][3]
                == json!({ "index": 3, "header": "Saldo", "shape": "number, 2 decimals, all positive" })
    });

    Ok(())
}

/// The PHP test mocks `JevClient::send` to see it called with a 5-second timeout and two attempts;
/// here Jev keeps failing transiently, so the two attempts show as two requests.
#[laravel::test(app = app_with_typesafe)]
async fn it_gives_the_user_facing_request_two_short_attempts_by_default(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    let jev = http::fake().with(JEV, http::response().status(503));

    app.post("/api/import/column-suggestions")
        .acting_as(&user)
        .json(json!({ "kind": "transaction", "columns": bank_export_columns() }))
        .await
        .assert_ok()
        .assert_json(json!({ "data": null, "cached": false }));

    jev.assert_sent_count(2);

    Ok(())
}

async fn suggest(app: &Application, user: &User, payload: &Value) -> TestResponse {
    app.post("/api/import/column-suggestions")
        .acting_as(user)
        .json(payload.clone())
        .await
}

fn transaction_columns() -> Value {
    json!({ "kind": "transaction", "columns": bank_export_columns() })
}

/// Exactly one error was reported, and it says `says`: PHP's `assertReported(ImportMappingUnavailableException)`.
fn assert_reported_once(logs: &Logs, says: &str) {
    let reported = logs.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0]
            .field("message")
            .is_some_and(|message| message.contains(says)),
        "{reported:?}"
    );
}

/// A failure is reported once per window and kind: each case starts a window of its own.
async fn new_report_windows() -> laravel::Result<()> {
    for reason in ["exhausted", "rejected", "malformed"] {
        cache::forget(&format!("ai-import-mapping:reported:{reason}")).await?;
    }

    Ok(())
}

#[laravel::test(app = app_with_typesafe)]
async fn it_falls_back_once_jev_keeps_failing_transiently_and_reports_it(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    let failures: [fn() -> FakeHandler; 3] = [
        || http::response().status(429).into(),
        || http::response().status(503).into(),
        http::failed_connection,
    ];
    for failure in failures {
        new_report_windows().await?;
        let jev = http::fake().with(JEV, http::sequence().push(failure()).push(failure()));
        let logs = Logs::capture();

        suggest(&app, &user, &transaction_columns())
            .await
            .assert_ok()
            .assert_json(json!({ "data": null, "cached": false }));

        jev.assert_sent_count(2);
        assert_reported_once(&logs, "failed transiently on all 2 attempts");
    }

    Ok(())
}

#[laravel::test(app = app_with_typesafe)]
async fn it_reports_a_rejected_request_and_falls_back(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    let jev = http::fake().with(
        JEV,
        http::response().status(401).json(json!({ "error": "invalid key" })),
    );
    let logs = Logs::capture();

    suggest(&app, &user, &transaction_columns())
        .await
        .assert_ok()
        .assert_json(json!({ "data": null, "cached": false }));

    jev.assert_sent_count(1);
    assert_reported_once(&logs, "returned 401");

    Ok(())
}

#[laravel::test(app = fifteen_minute_reports)]
async fn it_reports_a_run_of_failed_answers_once_per_window_not_once_per_file(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    for (status, body) in [(503, json!([])), (401, json!({ "error": "invalid key" }))] {
        let _jev = http::fake().with(JEV, http::response().status(status).json(body));
        let logs = Logs::capture();

        suggest(&app, &user, &transaction_columns()).await.assert_ok();
        suggest(&app, &user, &transaction_columns()).await.assert_ok();
        assert_eq!(logs.reported().len(), 1, "{status}: {:?}", logs.reported());

        app.travel(16.minutes());
        suggest(&app, &user, &transaction_columns()).await.assert_ok();
        assert_eq!(logs.reported().len(), 2, "{status}: {:?}", logs.reported());
    }

    Ok(())
}

#[laravel::test(app = app_with_typesafe)]
async fn an_unreadable_answer_is_neither_returned_nor_cached_and_is_reported_once(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    let payload = json!({ "kind": "balance", "columns": [{ "header": "Date", "shape": "date (yyyy-mm-dd)" }] });
    for body in [
        json!({ "model": "jev-latest" }),
        json!({ "answers": "oops" }),
        json!({ "answers": {
            "balance_date": { "choice": "9", "confidence": 0.9 },
            "balance": { "choice": "banana", "confidence": 0.9 },
            "invested_amount": { "choice": "none" },
        } }),
    ] {
        new_report_windows().await?;
        let jev = http::fake().with(JEV, http::response().json(body.clone()));
        let logs = Logs::capture();

        for _ in 0..2 {
            suggest(&app, &user, &payload)
                .await
                .assert_ok()
                .assert_json(json!({ "data": null, "cached": false }));
        }

        jev.assert_sent_count(2);
        assert_reported_once(&logs, "without a single readable field");
    }

    Ok(())
}
