//! `App\Http\Controllers\Settings\LabelController`. Its HTTP tests (`tests/Feature/LabelTest.php`,
//! `ArchivedLabelsTest.php`) run against this app as they are; these cover what they leave out.

use app::locale::Translations;
use app::models::{Label, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_label_picker_gets_the_label_as_php_creates_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let response = app
        .post("/settings/labels")
        .acting_as(&user)
        .header("accept", "application/json")
        .form([("name", "Trip"), ("color", "teal")])
        .await;

    response.assert_created().assert_json_path("data.name", "Trip");
    let mut keys: Vec<_> = response.json()["data"]
        .as_object()
        .expect("a label")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    assert_eq!(keys, ["color", "created_at", "id", "name", "updated_at", "user_id"]);

    Ok(())
}

#[laravel::test]
async fn a_form_archives_and_unarchives_a_label(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let label = Label::factory().for_(Label::user, &user).create().await?;
    let archive = |archived: &'static str| {
        app.patch(&format!("/settings/labels/{}/archived", label.id))
            .acting_as(&user)
            .form([("archived", archived)])
    };

    archive("1").await.assert_redirect();
    let archived_at = label.fresh().await?.expect("the label").archived_at;
    assert!(archived_at.is_some());

    archive("1").await.assert_redirect();
    assert_eq!(label.fresh().await?.expect("the label").archived_at, archived_at);

    archive("0").await.assert_redirect();
    assert_eq!(label.fresh().await?.expect("the label").archived_at, None);

    Ok(())
}

#[laravel::test]
async fn a_deleted_label_is_not_found(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let label = Label::factory().for_(Label::user, &user).create().await?;

    app.delete(&format!("/settings/labels/{}", label.id))
        .acting_as(&user)
        .await
        .assert_redirect();
    app.patch(&format!("/settings/labels/{}", label.id))
        .acting_as(&user)
        .form([("name", "Again")])
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn it_translates_the_archived_clash_message(_app: Application) {
    assert_eq!(
        Translations::of("es")
            .get("There is an archived label called “:name”. Unarchive it instead of reusing its name."),
        "Ya tienes una etiqueta archivada llamada «:name». Desarchívala en lugar de reutilizar su nombre."
    );
}
