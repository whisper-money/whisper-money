//! `POST /api/import/column-suggestions`: the gate's answer, a suggestion from a faked Jev, and the
//! in-process tests of `tests/Feature/Api/ImportColumnSuggestionTest.php`. No provider is reached.

use app::models::User;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const JEV: &str = "api.typesafe.ai/*";

fn app_without_typesafe() -> Application {
    app::testing::configure().with_env("TYPESAFE_API_KEY", "").create()
}

fn app_with_typesafe() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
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
