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
