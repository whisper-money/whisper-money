//! `TELEMETRY_ENABLED`: the root view tells the frontend not to start PostHog (`lib/posthog.ts`).

use laravel::testing::prelude::*;

const OFF: &str = r#"<meta name="telemetry" content="off">"#;

fn without_telemetry() -> Application {
    app::testing::configure()
        .with_env("TELEMETRY_ENABLED", "false")
        .create()
}

#[laravel::test]
async fn a_page_leaves_telemetry_on_unless_told_otherwise(app: Application) {
    app.get("/login").await.assert_ok().assert_dont_see_html(OFF);
}

#[laravel::test(app = without_telemetry)]
async fn a_page_turns_telemetry_off_before_any_script(app: Application) {
    let page = app.get("/login").await;
    page.assert_ok();
    let html = page.text();

    let tag = html.find(OFF).expect("the tag");
    assert!(tag < html.find("<script").expect("a script"));
}

/// A tab opened before the change has the same build's version, without the suffix.
#[laravel::test(app = without_telemetry)]
async fn turning_telemetry_off_reloads_the_pages_that_still_have_it_on(app: Application) {
    let visit = |version: String| {
        app.get("/login")
            .header("x-inertia", "true")
            .header("x-inertia-version", version)
    };
    let refused = visit("an-older-build".to_owned()).await;
    refused.assert_conflict();
    let current = refused.header("x-inertia-version").expect("a version").to_owned();
    let before = current.strip_suffix("-telemetry-off").expect("the suffix").to_owned();

    visit(current).await.assert_ok();
    visit(before).await.assert_conflict();
}
