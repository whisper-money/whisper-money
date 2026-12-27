//! `SetLocale`, ported from the PHP app's `tests/Feature/SetLocaleTest.php`: the language a page is
//! translated into shows as the root view's `lang`, and the region lands on the user's row.

use app::models::User;
use laravel::db;
use laravel::testing::prelude::*;

#[laravel::test]
async fn set_locale_applies_a_supported_lang_query(app: Application) {
    for language in ["en", "es", "fr"] {
        app.get(format!("/privacy?lang={language}"))
            .await
            .assert_see(&format!(r#"<html lang="{language}""#));
    }
}

#[laravel::test]
async fn set_locale_ignores_an_unsupported_lang_query(app: Application) {
    app.get("/privacy?lang=de")
        .header("accept-language", "en-US")
        .await
        .assert_see(r#"<html lang="en""#);
}

#[laravel::test]
async fn set_locale_detects_the_language_from_the_header(app: Application) {
    for (header, expected) in [
        ("fr-FR,fr;q=0.9,en;q=0.8", "fr"),
        ("es-ES,es;q=0.9", "es"),
        ("de-DE,de;q=0.9", "en"),
    ] {
        app.get("/privacy")
            .header("accept-language", header)
            .await
            .assert_see(&format!(r#"<html lang="{expected}""#));
    }
}

#[laravel::test]
async fn set_locale_pins_the_region_the_browser_asks_for_onto_a_user_who_has_none(
    app: Application,
) -> laravel::Result<()> {
    for (language, header, expected) in [
        ("es", Some("es-MX,es;q=0.9,en;q=0.8"), "es-MX"),
        ("en", Some("en-GB,en;q=0.9"), "en-GB"),
        ("es", Some("en;q=0.5,es-AR;q=0.9"), "es-AR"),
        ("es", Some("es-419,es;q=0.9"), "es-419"),
        ("fr", Some("nb-NO,nb;q=0.9"), "fr-FR"),
        ("es", None, "es-ES"),
        ("es", Some("es"), "es-ES"),
        ("en", Some("en"), "en-US"),
        ("fr", Some("fr"), "fr-FR"),
    ] {
        let user = insert_user(language, None).await?;

        let request = app.get("/privacy").acting_as(&user);
        match header {
            Some(header) => request.header("accept-language", header).await,
            None => request.await,
        }
        .assert_ok();

        assert_eq!(
            format_locale_of(&user).await?.as_deref(),
            Some(expected),
            "{language} with {header:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn set_locale_never_overwrites_a_region_the_reader_already_has(app: Application) -> laravel::Result<()> {
    let user = insert_user("es", Some("es-MX")).await?;

    app.get("/privacy")
        .acting_as(&user)
        .header("accept-language", "en-US,en;q=0.9")
        .await
        .assert_ok();

    assert_eq!(format_locale_of(&user).await?.as_deref(), Some("es-MX"));

    Ok(())
}

#[laravel::test]
async fn set_locale_does_not_let_a_lang_query_decide_the_region_fallback(app: Application) -> laravel::Result<()> {
    let user = insert_user("es", None).await?;

    app.get("/privacy?lang=en")
        .acting_as(&user)
        .header("accept-language", "nb-NO")
        .await
        .assert_ok();

    assert_eq!(format_locale_of(&user).await?.as_deref(), Some("es-ES"));

    Ok(())
}

async fn insert_user(language: &str, format_locale: Option<&str>) -> laravel::Result<User> {
    let id = laravel::str::uuid();
    let email = format!("{id}@example.com");
    db::query!(
        "INSERT INTO users (id, name, email, password, locale, format_locale, created_at, updated_at)
        VALUES ({id}, 'Reader', {email}, 'not-a-hash', {language}, {format_locale}, NOW(), NOW())"
    )
    .insert()
    .await?;

    Ok(User::find(id).await?.expect("the user was just inserted"))
}

async fn format_locale_of(user: &User) -> laravel::Result<Option<String>> {
    Ok(User::find(user.id).await?.and_then(|user| user.format_locale))
}

#[laravel::test]
async fn set_locale_takes_the_last_of_a_repeated_lang_query(app: Application) {
    app.get("/privacy?lang=es&lang=fr&demo=1&demo=0")
        .await
        .assert_ok()
        .assert_see(r#"<html lang="fr""#);
}
