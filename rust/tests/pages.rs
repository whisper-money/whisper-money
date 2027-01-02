#[path = "pages/admin.rs"]
mod admin;

use laravel::testing::prelude::*;

#[laravel::test]
async fn the_privacy_page_renders_its_react_page(app: Application) {
    app.get("/privacy")
        .await
        .assert_ok()
        .assert_inertia()
        .component("privacy")
        .has("appUrl");
}

#[laravel::test]
async fn the_terms_page_renders_its_react_page(app: Application) {
    app.get("/terms")
        .await
        .assert_ok()
        .assert_inertia()
        .component("terms")
        .has("appUrl");
}

#[laravel::test]
async fn the_app_shell_renders_without_a_user(app: Application) {
    app.get("/offline")
        .await
        .assert_ok()
        .assert_header("x-robots-tag", "noindex, nofollow")
        .assert_inertia()
        .component("offline")
        .equals("auth.user", serde_json::Value::Null);
}

#[laravel::test]
async fn the_health_check_responds(app: Application) {
    app.get("/up").await.assert_ok();
}

#[cfg(not(feature = "test-hooks"))]
#[laravel::test]
async fn the_test_hooks_are_not_mounted_without_the_feature(app: Application) {
    app.get("/_test/health").await.assert_not_found();
}

#[cfg(not(feature = "test-hooks"))]
#[laravel::test]
async fn responses_do_not_name_their_route_without_the_feature(app: Application) {
    app.get("/privacy")
        .await
        .assert_ok()
        .assert_header_missing("x-parity-route");
}
