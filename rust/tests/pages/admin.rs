//! The admin's front page and user list (`AdminTest.php`, `AdminUsersPageTest.php`) and the
//! sign-up chart (`SignupChartTest.php`, in [`signup_chart`]). Both pages are cross-checked
//! against PHP over random users, activity, newsletters and integration requests in
//! [`cross_check`].

#[path = "admin/commands.rs"]
mod commands;
#[path = "admin/cross_check.rs"]
mod cross_check;
#[path = "admin/integration_requests.rs"]
mod integration_requests;
#[path = "admin/signup_chart.rs"]
mod signup_chart;

use std::sync::{Arc, Mutex};

use app::config::accounts::Accounts;
use app::enums::IntegrationRequestStatus;
use app::models::{IntegrationRequest, IntegrationRequestVote, Newsletter, User, UserActiveDay};
use app::services::signup_chart::signup_chart;
use app::support::period_selection::PeriodSelection;
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const ADMIN_EMAIL: &str = "admin@whisper.test";

/// `config(['app.admin_email' => 'admin@whisper.test'])`.
fn admin_app() -> Application {
    app::testing::configure()
        .with_config(|config, _| {
            config.section_mut::<Accounts>().admin_emails = vec![ADMIN_EMAIL.to_owned()];
        })
        .create()
}

async fn admin() -> laravel::Result<User> {
    create!(User::factory() { email: ADMIN_EMAIL }).await
}

async fn user_created_at(at: &str) -> laravel::Result<User> {
    create!(User::factory() { created_at: Some(at.parse::<Timestamp>()?) }).await
}

async fn users_created_at(count: usize, at: &str) -> laravel::Result<()> {
    for _ in 0..count {
        user_created_at(at).await?;
    }

    Ok(())
}

async fn active_on(user: &User, date: &str) -> laravel::Result<()> {
    create!(UserActiveDay {
        user_id: user.id,
        date: date.parse::<Date>()?
    })
    .await?;

    Ok(())
}

async fn chart(period_type: &str, period: Option<&str>) -> laravel::Result<Value> {
    signup_chart(&PeriodSelection::new(Some(period_type), period)).await
}

/// Every query run from now on, as SQL: `DB::enableQueryLog()`.
fn record_queries() -> Arc<Mutex<Vec<String>>> {
    let queries = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&queries);
    db::listen(move |query| {
        if let Ok(mut log) = log.lock() {
            log.push(query.sql.clone());
        }
    });

    queries
}

fn point<'a>(chart: &'a Value, start: &str) -> &'a Value {
    chart["points"]
        .as_array()
        .and_then(|points| points.iter().find(|point| point["start"] == start))
        .unwrap_or_else(|| panic!("no point starts on {start}"))
}

fn sum(chart: &Value, pick: impl Fn(&Value) -> &Value) -> i64 {
    chart["points"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|point| pick(point).as_i64())
        .sum()
}

// `AdminTest.php`

#[laravel::test(app = admin_app)]
async fn a_signed_in_user_who_is_not_the_admin_gets_a_404_on_every_admin_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for uri in ["/admin", "/admin/users"] {
        app.get(uri).acting_as(&user).await.assert_not_found();
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_admin_gets_the_page_with_the_pending_integration_request_count(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    for status in [
        IntegrationRequestStatus::Pending,
        IntegrationRequestStatus::Pending,
        IntegrationRequestStatus::Approved,
    ] {
        create!(IntegrationRequest::factory() { status: status }).await?;
    }

    for (uri, component) in [("/admin", "admin/index"), ("/admin/users", "admin/users")] {
        app.get(uri)
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .component(component)
            .equals("pendingIntegrationRequestCount", 2)
            .missing("commands")
            .missing("result");
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_page_lists_the_five_newest_users_and_how_many_there_are(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let admin = admin().await?;
    let newest = user_created_at("2026-11-27T12:01:00Z").await?;
    users_created_at(12, "2026-11-26T12:00:00Z").await?;
    let mut deleted = user_created_at("2026-11-27T12:02:00Z").await?;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    app.get("/admin")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("latestUsers", 5)
        .equals("latestUsers.0.id", newest.id.to_string())
        .equals("latestUsers.0.created_at", "2026-11-27T12:01:00+00:00")
        .equals("userCount", 14)
        .missing("users");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_page_counts_sign_ups_in_the_last_seven_days_against_the_seven_before(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let admin = admin().await?;
    users_created_at(3, "2026-11-24T09:00:00Z").await?;
    user_created_at("2026-11-20T12:00:01Z").await?;
    users_created_at(2, "2026-11-15T09:00:00Z").await?;
    // Exactly fourteen days ago is still the previous week; before that, neither.
    user_created_at("2026-11-13T12:00:00Z").await?;
    user_created_at("2026-11-01T09:00:00Z").await?;

    app.get("/admin")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        // The admin signed up just now: one of the five this week.
        .equals("recentSignups", json!({ "current": 5, "previous": 3 }))
        .equals("userCount", 9);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_page_shows_the_scheduled_newsletter_that_goes_out_first_in_the_admins_language(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let at = |text: &str| text.parse::<Timestamp>().map(Some);
    create!(Newsletter::factory().scheduled(at("2026-12-02T12:00:00Z")?) { subject_es: "Más tarde", subject_en: "Later" })
        .await?;
    let first = create!(Newsletter::factory().scheduled(at("2026-11-29T12:00:00Z")?) {
        subject_es: "Pronto",
        subject_en: "Soon",
    })
    .await?;
    create!(Newsletter::factory() { subject_en: "A draft" }).await?;
    create!(Newsletter::factory().sent() { subject_en: "Already out" }).await?;
    let admin = create!(User::factory() { email: ADMIN_EMAIL, locale: Some("es".to_owned()) }).await?;

    app.get("/admin")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(
            "nextNewsletter",
            json!({
                "id": first.id,
                "subject": "Pronto",
                "scheduled_at": "2026-11-29T12:00:00+00:00",
                "timezone": "Europe/Madrid",
            }),
        );

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_next_newsletter_is_null_when_none_is_scheduled(app: Application) -> laravel::Result<()> {
    Newsletter::factory().create().await?;
    Newsletter::factory().sent().create().await?;

    app.get("/admin")
        .acting_as(&admin().await?)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("nextNewsletter", Value::Null);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_page_lists_the_most_voted_pending_requests_with_their_votes_and_author(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let mut author = create!(User::factory() { email: "author@whisper.test" }).await?;
    let voter = User::factory().create().await?;
    let mut requests = Vec::new();
    for votes in [0, 3, 1, 0, 2, 0] {
        let request =
            create!(IntegrationRequest::factory() { user_id: author.id, name: format!("{votes} votes") }).await?;
        for vote in 0..votes {
            // The same user votes twice for the most voted one.
            let user_id = if vote == 0 { author.id } else { voter.id };
            create!(IntegrationRequestVote {
                integration_request_id: request.id,
                user_id: user_id
            })
            .await?;
        }
        requests.push(request);
    }
    create!(IntegrationRequest::factory() { status: IntegrationRequestStatus::Rejected, name: "Rejected" }).await?;
    // Authors who deleted their account still sign their requests.
    update!(author {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    let admin = admin().await?;
    let response = app.get("/admin").acting_as(&admin).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page.prop("integrationRequests").cloned().unwrap_or_default();

    let names = rows
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["name"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 5);
    assert_eq!(&names[..3], ["3 votes", "2 votes", "1 votes"]);
    assert_eq!(rows[0]["votes_count"], 3);
    assert_eq!(rows[0]["voters_count"], 2);
    assert_eq!(rows[0]["submitted_by"], "author@whisper.test");
    assert_eq!(rows[0]["status"], "pending");
    assert_eq!(rows[0]["created_at"], "2026-11-27T12:00:00+00:00");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_page_opens_the_chart_on_the_month_in_progress(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let admin = admin().await?;
    users_created_at(2, "2026-11-20T09:00:00Z").await?;

    app.get("/admin")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("signupChart.period_type", "month")
        .equals("signupChart.period", "2026-11")
        .has_count("signupChart.points", 30)
        .equals("signupChart.points.19.start", "2026-11-20")
        .equals("signupChart.points.19.signups", 2)
        // The admin's own request is today's activity.
        .equals("signupChart.points.26.signups", 1)
        .equals("signupChart.points.26.active_users", 1)
        .equals("signupChart.points.27.signups", Value::Null);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_chart_follows_the_period_in_the_query_and_drops_one_that_does_not_parse(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let admin = admin().await?;
    let cases = [
        ("period_type=month&period=2026-03", "month", "2026-03"),
        ("period_type=quarter&period=2026-Q2", "quarter", "2026-Q2"),
        ("period_type=year&period=2025", "year", "2025"),
        ("period_type=month&period=2026-13", "month", "2026-11"),
        ("period_type=quarter&period=2026-03", "quarter", "2026-Q4"),
        ("period_type=week&period=2026-03", "month", "2026-03"),
        // A repeated key keeps its last value; an array is no period at all.
        ("period_type=year&period=2024&period=2025", "year", "2025"),
        ("period_type=year&period[]=2025", "year", "2026"),
        ("period_type=year&period=2025&period[]=2024", "year", "2026"),
        ("period_type=year&period[]=2024&period=2025", "year", "2025"),
        // `TrimStrings` and `ConvertEmptyStringsToNull` run on the query too.
        ("period_type=month&period=2026-03%0A", "month", "2026-03"),
        ("period_type=quarter&period=%202026-Q2%0A", "quarter", "2026-Q2"),
        ("period_type=%20year%20&period=", "year", "2026"),
    ];

    for (query, period_type, period) in cases {
        app.get(format!("/admin?{query}"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("signupChart.period_type", period_type)
            .equals("signupChart.period", period);
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_partial_reload_of_the_chart_computes_nothing_else(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let page = app
        .get("/admin?period_type=year&period=2025")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    let queries = record_queries();

    page.reload_only(&["signupChart"])
        .await
        .equals("signupChart.period", "2025")
        .missing("latestUsers")
        .missing("recentSignups")
        .missing("nextNewsletter")
        .missing("integrationRequests");

    let queries = queries.lock().map(|queries| queries.clone()).unwrap_or_default();
    assert!(queries.iter().any(|sql| sql.contains("users")), "{queries:#?}");
    assert!(
        queries
            .iter()
            .all(|sql| !sql.contains("integration_requests") && !sql.contains("newsletters")),
        "{queries:#?}",
    );

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn pages_outside_admin_do_not_count_integration_requests(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let queries = record_queries();

    app.get("/settings/appearance")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("pendingIntegrationRequestCount");

    let queries = queries.lock().map(|queries| queries.clone()).unwrap_or_default();
    assert!(!queries.is_empty());
    assert!(
        queries.iter().all(|sql| !sql.contains("integration_requests")),
        "{queries:#?}"
    );

    Ok(())
}

// `AdminUsersPageTest.php`

#[laravel::test(app = admin_app)]
async fn every_user_is_listed_newest_first_50_to_a_page(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    let admin = create!(User::factory() {
        email: ADMIN_EMAIL,
        created_at: Some("2025-11-27T12:00:00Z".parse::<Timestamp>()?),
    })
    .await?;
    let newest = user_created_at("2026-11-27T12:01:00Z").await?;
    users_created_at(54, "2026-11-27T12:00:00Z").await?;
    let mut deleted = user_created_at("2026-11-27T12:02:00Z").await?;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    app.get("/admin/users")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/users")
        .has_count("users.data", 50)
        .equals("users.data.0.id", newest.id.to_string())
        .equals("users.total", 56)
        .equals("users.per_page", 50)
        .equals("users.last_page", 2);

    app.get("/admin/users?page=2")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("users.data", 6)
        .equals("users.data.5.id", admin.id.to_string())
        .equals("users.data.5.email", ADMIN_EMAIL);

    Ok(())
}
