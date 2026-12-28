//! Every visit of `fixtures/public-pages.json` made here: the landing page over the same
//! banks and accounts, and the other public pages, with the props, the headers for search engines
//! and the HTML PHP answered with.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::support::first_difference;

const FIXTURE: &str = include_str!("fixtures/public-pages.json");

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
    pages: Vec<Visit>,
    html: Vec<Html>,
}

#[derive(Deserialize)]
struct Case {
    user: Visitor,
    rows: Map<String, Value>,
    visits: Vec<Visit>,
}

#[derive(Deserialize)]
struct Visitor {
    id: Uuid,
    email: String,
    locale: Option<String>,
}

#[derive(Deserialize)]
struct Visit {
    uri: String,
    language: Option<String>,
    user: Option<Uuid>,
    can_register: bool,
    component: String,
    robots: Option<String>,
    link: Option<String>,
    props: Map<String, Value>,
}

#[derive(Deserialize)]
struct Html {
    uri: String,
    appearance: Option<String>,
    body: String,
}

fn app_closed_to_sign_ups() -> Application {
    app::testing::configure()
        .with_env("REGISTRATION_ENABLED", "false")
        .create()
}

#[laravel::test]
async fn the_landing_page_matches_the_recording_over_random_banks(app: Application) -> laravel::Result<()> {
    replay_cases(&app, true).await
}

#[laravel::test(app = app_closed_to_sign_ups)]
async fn the_landing_page_matches_the_recording_with_sign_ups_closed(app: Application) -> laravel::Result<()> {
    replay_cases(&app, false).await
}

async fn replay_cases(app: &Application, can_register: bool) -> laravel::Result<()> {
    let fixture: Fixture = serde_json::from_str(FIXTURE)?;
    let cases = fixture
        .cases
        .iter()
        .filter(|case| case.visits[0].can_register == can_register)
        .collect::<Vec<_>>();
    assert!(cases.len() >= 5, "the fixture has {} such cases", cases.len());

    for case in cases {
        for table in ["cache", "accounts", "banking_connections", "banks", "users"] {
            db::table(table).delete().await?;
        }
        let user = create!(User::factory() {
            id: case.user.id,
            email: case.user.email.as_str(),
            locale: case.user.locale.clone(),
        })
        .await?;
        for table in ["banking_connections", "banks", "accounts"] {
            for row in case.rows[table].as_array().into_iter().flatten() {
                insert(table, row).await?;
            }
        }

        for visit in &case.visits {
            let props = visit_page(app, visit, visit.user.map(|_| &user)).await;
            let own = props
                .into_iter()
                .filter(|(prop, _)| visit.props.contains_key(prop))
                .collect();
            assert_same_props(visit, own);
        }
    }

    Ok(())
}

#[laravel::test]
async fn every_public_page_matches_the_recording_in_each_language(app: Application) -> laravel::Result<()> {
    let fixture: Fixture = serde_json::from_str(FIXTURE)?;
    for visit in &fixture.pages {
        let mut props = visit_page(&app, visit, None).await;
        props.remove("translations");
        // The framework's own, for the client's `serverHead`: empty, or its title would hide the page's.
        assert_eq!(props.remove("head"), Some(json!([])));
        assert_same_props(visit, props);
    }

    Ok(())
}

#[laravel::test]
async fn the_html_is_the_recorded_one(app: Application) -> laravel::Result<()> {
    let fixture: Fixture = serde_json::from_str(FIXTURE)?;
    for page in &fixture.html {
        let mut request = app.get(&page.uri).header("accept-language", "es");
        if let Some(appearance) = &page.appearance {
            request = request.cookie("appearance", appearance);
        }
        let response = request.await;

        assert_eq!(
            skeleton(&response.text()),
            skeleton(&page.body),
            "{} with appearance {:?}",
            page.uri,
            page.appearance
        );
    }

    Ok(())
}

/// Opens the page as PHP opened it, and the props it answers with.
async fn visit_page(app: &Application, visit: &Visit, user: Option<&User>) -> Map<String, Value> {
    let mut request = app.get(&visit.uri).header("x-inertia", "true");
    if let Some(language) = &visit.language {
        request = request.header("accept-language", language);
    }
    if let Some(user) = user {
        request = request.acting_as(user);
    }
    let response = request.await;

    response.assert_ok();
    assert_eq!(
        response.header("x-robots-tag"),
        visit.robots.as_deref(),
        "{}",
        visit.uri
    );
    assert_eq!(response.header("link"), visit.link.as_deref(), "{}", visit.uri);
    let page = response.json();
    assert_eq!(page["component"], visit.component.as_str(), "{}", visit.uri);

    page["props"].as_object().cloned().unwrap_or_default()
}

fn assert_same_props(visit: &Visit, mut props: Map<String, Value>) {
    // PHP's pages were captured at 0.2.16; the version moves with every release, the rest doesn't.
    let mut expected = json!(visit.props);
    if let Some(expected) = expected.as_object_mut() {
        expected.remove("version");
    }
    props.remove("version");

    if let Some(difference) = first_difference("props", &Value::Object(props), &expected) {
        panic!("{} in {:?}: {difference}", visit.uri, visit.language);
    }
}

/// A row as PHP wrote it: the generator's columns are all strings or nulls.
async fn insert(table: &str, row: &Value) -> laravel::Result<()> {
    let row = row.as_object().expect("a row");
    let columns = row.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
    let placeholders = vec!["?"; row.len()].join(", ");
    // Only the fixture's own table and column names go into the SQL.
    let mut query = db::default_connection()?.query(db::AssertSqlSafe(format!(
        "insert into {table} ({columns}) values ({placeholders})"
    )));
    for value in row.values() {
        query = query.bind(value.as_str().map(str::to_owned));
    }
    query.insert().await?;

    Ok(())
}

/// The page's tags and text one per line, without what depends on the build (Vite's tags) or is
/// compared as props (the page's data), and without comments or indentation.
fn skeleton(html: &str) -> String {
    let without = [
        r"(?s)<!--.*?-->",
        r#"(?s)<script[^>]*type="module"[^>]*>.*?</script>"#,
        r#"<link[^>]*rel="(?:stylesheet|preload|modulepreload)"[^>]*>"#,
    ]
    .iter()
    .fold(html.to_owned(), |html, pattern| {
        Regex::new(pattern)
            .expect("a pattern")
            .replace_all(&html, "")
            .into_owned()
    });
    let without_data = Regex::new(r#"(?s)(<script[^>]*data-page[^>]*>).*?(</script>)"#)
        .expect("a pattern")
        .replace_all(&without, "$1$2")
        .replace('>', ">\n")
        .replace('<', "\n<");

    without_data
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
