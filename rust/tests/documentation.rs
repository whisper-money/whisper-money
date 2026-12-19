//! The public documentation and `robots.txt`, ported from the PHP app's
//! `tests/Feature/DocumentationTest.php`: the page, its Markdown twin, the index for agents, a
//! moved page and the slugs the routes refuse.

use laravel::testing::prelude::*;

#[laravel::test]
async fn the_index_shows_the_default_page_with_its_neighbours_and_languages(app: Application) {
    app.get("/documentation?lang=es")
        .await
        .assert_ok()
        .assert_inertia()
        .component("documentation/show")
        .equals("document.slug", "getting-started")
        .equals("document.locale", "es")
        .equals("document.markdownUrl", "/documentation/getting-started.md?lang=es")
        .equals("neighbours.previous", json!(null))
        .equals("languages.1", json!({"locale": "es", "label": "Español", "url": "/documentation/getting-started?lang=es", "active": true}));
}

#[laravel::test]
async fn a_page_nested_under_another_is_served_at_its_own_path(app: Application) {
    let response = app.get("/documentation/transactions/import?lang=en").await;

    response
        .assert_ok()
        .assert_inertia()
        .equals("document.slug", "transactions/import")
        .equals("document.title", "Import transactions");
    response.assert_header_contains(
        "link",
        "/documentation/transactions/import.md?lang=en>; rel=\"alternate\"; type=\"text/markdown\"",
    );
}

#[laravel::test]
async fn an_english_only_page_read_in_spanish_is_the_english_one(app: Application) {
    let response = app.get("/documentation/api/reference/spaces?lang=es").await;

    response.assert_ok().assert_inertia().equals("document.locale", "en");
    response.assert_header_contains(
        "link",
        "/documentation/api/reference/spaces?lang=en>; rel=\"canonical\"",
    );
}

#[laravel::test]
async fn a_page_is_served_as_markdown_for_agents(app: Application) {
    app.get("/documentation/transactions.md?lang=en")
        .await
        .assert_ok()
        .assert_header("content-type", "text/markdown; charset=UTF-8")
        .assert_header_contains("link", "/documentation/transactions?lang=en>; rel=\"canonical\"")
        .assert_see("Pages inside this one:")
        .assert_see("/documentation/transactions/import.md?lang=en)")
        .assert_see("Full documentation index:")
        .assert_dont_see("<div class=\"card\">");
}

#[laravel::test]
async fn the_markdown_index_lists_every_page_in_the_language_asked_for(app: Application) {
    app.get("/documentation.md?lang=es")
        .await
        .assert_ok()
        .assert_header("content-type", "text/markdown; charset=UTF-8")
        .assert_see("# Documentación de Whisper Money")
        .assert_see("/documentation/getting-started.md?lang=es)");
}

#[laravel::test]
async fn a_moved_page_redirects_in_html_and_in_markdown(app: Application) {
    app.get("/documentation/imports?lang=en")
        .await
        .assert_status(301)
        .assert_redirect_contains("/documentation/transactions/import?lang=en");
    app.get("/documentation/imports.md?lang=en")
        .await
        .assert_status(301)
        .assert_redirect_contains("/documentation/transactions/import.md?lang=en");
}

#[laravel::test]
async fn an_unknown_page_or_a_slug_the_route_refuses_is_not_found(app: Application) {
    app.get("/documentation/no-such-page").await.assert_not_found();
    app.get("/documentation/no-such-page.md").await.assert_not_found();
    app.get("/documentation/getting.started").await.assert_not_found();
    app.get("/documentation/.md").await.assert_not_found();
    app.get("/documentation/%C3%B1").await.assert_not_found();
}

#[laravel::test]
async fn a_slug_is_read_decoded_and_without_its_trailing_slash(app: Application) {
    app.get("/documentation/getting%2Dstarted/")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("document.slug", "getting-started");
    app.get("/documentation/")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("document.slug", "getting-started");
}

#[laravel::test]
async fn robots_keeps_the_app_out_of_search_engines_and_points_at_the_sitemap(app: Application) {
    let response = app.get("/robots.txt").await;

    response
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=utf-8");
    assert!(response.text().starts_with("User-agent: *\nDisallow: /api/\n"));
    assert!(response.text().ends_with("/sitemap.xml\n"));
}
