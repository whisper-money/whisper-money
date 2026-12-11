//! `POST /api/import/column-suggestions` while the AI suggester isn't ported: the gate's answer,
//! and PHP's "no suggestion" answer to a user it lets through.

use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

fn app_without_typesafe() -> Application {
    app::testing::configure().with_env("TYPESAFE_API_KEY", "").create()
}

fn app_with_typesafe() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
        .create()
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
async fn column_suggestions_answer_with_no_suggestion_once_the_gate_lets_the_user_through(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;

    app.post("/api/import/column-suggestions")
        .acting_as(&user)
        .json(json!({ "kind": "transaction", "columns": [] }))
        .await
        .assert_ok()
        .assert_json(json!({ "data": null, "cached": false }));

    Ok(())
}
