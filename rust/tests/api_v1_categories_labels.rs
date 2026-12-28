//! `/api/v1/categories` and `/api/v1/labels`: the writes, the nesting rules, the delete
//! strategies and the savings-goal labels. The PHP suite (`tests/Feature/Api/V1`) covers the rest
//! against this app.

use app::enums::{CategoryCashflowDirection, CategoryType, LabelSource};
use app::models::{Category, Label, PersonalAccessToken, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn writer(user: &User) -> laravel::Result<String> {
    let abilities = vec!["api:read".to_owned(), "api:write".to_owned()];
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities, None).await?;

    Ok(format!("Bearer {plain}"))
}

#[laravel::test]
async fn a_child_takes_its_parents_type_and_direction(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let parent = create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Savings,
        cashflow_direction: CategoryCashflowDirection::Outflow,
    })
    .await?;

    let response = app
        .post("/api/v1/categories")
        .header("authorization", &bearer)
        .json(json!({
            "name": "Rainy day", "icon": "PiggyBank", "color": "green", "type": "expense",
            "parent_id": parent.id,
        }))
        .await;

    response
        .assert_status(201)
        .assert_json_path("data.type", json!("savings"))
        .assert_json_path("data.cashflow_direction", json!("outflow"))
        .assert_json_path("data.parent_id", json!(parent.id));

    Ok(())
}

#[laravel::test]
async fn nesting_under_a_descendant_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let root = create!(Category::factory() { user_id: user.id }).await?;
    let child = create!(Category::factory().child_of(&root) {}).await?;

    app.patch(format!("/api/v1/categories/{}", root.id))
        .header("authorization", &bearer)
        .json(json!({ "parent_id": child.id }))
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.parent_id",
            json!(["A category cannot be nested under itself or one of its children."]),
        );
    assert_eq!(Category::find_or_fail(root.id).await?.parent_id, None);

    Ok(())
}

#[laravel::test]
async fn deleting_with_promote_lifts_the_children_to_the_root(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let root = create!(Category::factory() { user_id: user.id }).await?;
    let child = create!(Category::factory().child_of(&root) {}).await?;

    app.delete(format!("/api/v1/categories/{}?strategy=promote", root.id))
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_exact_json(json!({ "id": root.id, "deleted": true, "strategy": "promote" }));

    assert!(Category::find_or_fail(root.id).await?.deleted_at.is_some());
    assert_eq!(Category::find_or_fail(child.id).await?.parent_id, None);

    Ok(())
}

#[laravel::test]
async fn a_goal_label_takes_a_new_color_but_keeps_its_name_and_cannot_be_deleted(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let label = create!(Label::factory() { user_id: user.id, source: LabelSource::SavingsGoal }).await?;
    let path = format!("/api/v1/labels/{}", label.id);

    app.patch(&path)
        .header("authorization", &bearer)
        .json(json!({ "color": "green" }))
        .await
        .assert_ok()
        .assert_json_path("data.color", json!("green"));
    app.patch(&path)
        .header("authorization", &bearer)
        .json(json!({ "name": "Elsewhere" }))
        .await
        .assert_status(422);
    app.delete(&path)
        .header("authorization", &bearer)
        .await
        .assert_status(422);

    let label = Label::find_or_fail(label.id).await?;
    assert_ne!(label.name, "Elsewhere");
    assert!(label.deleted_at.is_none());

    Ok(())
}

#[laravel::test]
async fn archiving_a_label_keeps_its_first_archive_time(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let label = create!(Label::factory().archived() { user_id: user.id }).await?;
    let archived_at = label.archived_at;

    app.patch(format!("/api/v1/labels/{}", label.id))
        .header("authorization", &bearer)
        .json(json!({ "archived": true }))
        .await
        .assert_ok()
        .assert_json_path("data.archived", json!(true));
    assert_eq!(Label::find_or_fail(label.id).await?.archived_at, archived_at);

    app.patch(format!("/api/v1/labels/{}", label.id))
        .header("authorization", &bearer)
        .json(json!({ "archived": "0" }))
        .await
        .assert_ok()
        .assert_json_path("data.archived_at", json!(null));

    Ok(())
}

/// PHP reads a JSON body through `(array) json_decode(...)`: a list's items are fields `0`, `1`…,
/// which the endpoint refuses, and a body that isn't JSON is no input at all.
#[laravel::test]
async fn a_body_that_isnt_a_json_object_reads_as_an_array_of_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;

    for (body, errors) in [
        ("[1,2]", json!(["name", "color", "0", "1"])),
        ("\"x\"", json!(["name", "color", "0"])),
        ("{bad", json!(["name", "color"])),
        ("null", json!(["name", "color"])),
    ] {
        let response = app
            .post("/api/v1/labels")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(body)
            .await;
        response.assert_status(422);
        let fields: Vec<String> = response.json()["errors"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(json!(fields), errors, "{body}");
    }

    Ok(())
}

/// PHP's `json_encode` writes an `errors` array keyed `0`, `1`… as a list.
#[laravel::test]
async fn errors_keyed_by_position_are_a_list(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;

    app.patch(format!("/api/v1/labels/{}", label.id))
        .header("authorization", &bearer)
        .header("content-type", "application/json")
        .body("[1,2]")
        .await
        .assert_status(422)
        .assert_exact_json(json!({
            "message": "This endpoint does not take a 0 field. (and 1 more error)",
            "errors": [["This endpoint does not take a 0 field."], ["This endpoint does not take a 1 field."]],
        }));

    Ok(())
}
