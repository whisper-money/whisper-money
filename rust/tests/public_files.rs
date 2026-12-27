//! What nginx does in front of the PHP app and Rust does itself: gzip, and the browser cache of the
//! files Vite fingerprints (`docker/nginx/nginx.conf`). And the `Cache-Control` Symfony gives the rest.

use laravel::testing::prelude::*;

const IMMUTABLE: &str = "public, max-age=31536000, immutable";

#[laravel::test]
async fn a_fingerprinted_asset_is_cached_for_good_and_a_missing_one_is_not(app: Application) {
    let assets = laravel::config().app.public_path("build/assets");
    let name = format!("test-{}.css", laravel::str::uuid());
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join(&name), "a { color: red }").unwrap();

    let found = app.get(format!("/build/assets/{name}")).await;
    let missing = app.get("/build/assets/missing.css").await;
    std::fs::remove_file(assets.join(&name)).unwrap();

    found.assert_ok().assert_header("cache-control", IMMUTABLE);
    missing.assert_not_found();
    assert_ne!(missing.header("cache-control"), Some(IMMUTABLE));
}

#[laravel::test]
async fn pages_and_files_are_gzipped_for_the_clients_that_take_it(app: Application) {
    for path in ["/privacy", "/sw.js"] {
        app.get(path)
            .header("accept-encoding", "gzip")
            .await
            .assert_ok()
            .assert_header("content-encoding", "gzip");
        app.get(path)
            .await
            .assert_ok()
            .assert_header_missing("content-encoding");
    }
}

/// What `public/sw.js` relies on: its own file is checked again on each visit, and the pages and
/// data it stores, or drops, come with PHP's statuses and `Cache-Control`.
#[laravel::test]
async fn the_service_worker_gets_the_responses_php_gives_it(app: Application) {
    app.get("/sw.js")
        .await
        .assert_ok()
        .assert_header_missing("cache-control")
        .assert_header_contains("content-type", "javascript");

    let stale = app
        .get("/privacy?from=1")
        .header("x-inertia", "true")
        .header("x-inertia-version", "an-older-build")
        .await;
    stale
        .assert_conflict()
        .assert_header("x-inertia-location", "http://localhost/privacy?from=1");
    // Without it the client doesn't take the 409 for a deploy, and keeps the worker's old pages.
    assert!(stale.header("x-inertia-version").is_some());

    let signed_out = app.get("/api/saved-filters").header("accept", "application/json").await;
    signed_out.assert_unauthorized();

    let redirected = app.get("/dashboard").await;
    redirected.assert_status(302);

    let page = app.get("/privacy").await;
    page.assert_ok();

    for response in [stale, signed_out, redirected, page, app.get("/missing").await] {
        response.assert_header("cache-control", "no-cache, private");
    }
    app.get("/documentation/imports")
        .await
        .assert_status(301)
        .assert_header_missing("cache-control");
}

/// A name longer than the file system takes isn't there, and the page says so as Laravel's does.
#[laravel::test]
async fn a_path_nothing_answers_is_phps_not_found_page(app: Application) {
    for path in ["missing".to_owned(), "a".repeat(600), "a/".repeat(3000)] {
        app.get(format!("/{path}"))
            .await
            .assert_not_found()
            .assert_see_html("<title>Not Found</title>")
            .assert_see_html("bg-white text-black");
        app.get(format!("/{path}"))
            .header("accept", "application/json")
            .await
            .assert_not_found()
            .assert_header("content-type", "application/json");
    }
}
